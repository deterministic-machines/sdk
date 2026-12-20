import { once } from "node:events";
import { Client } from "./client.ts";
import type { SandboxRun } from "./controller-api.ts";
import { DvmError } from "./errors.ts";
import { shellRequest, ShellInput } from "./shell.ts";

type Session = {
  client: Client;
  sandbox: number;
  id: number;
};

function size() {
  return { cols: process.stdout.columns || 80, rows: process.stdout.rows || 24 };
}

export function execute(sandbox: number, argv: string[], user?: string, apiUrl?: string) {
  return session(sandbox, { argv, user, stdin: false }, apiUrl);
}

export function shell(sandbox: number, user?: string, apiUrl?: string) {
  if (!process.stdin.isTTY || !process.stdout.isTTY) {
    throw new DvmError("A shell needs a terminal. For scripts use dvm exec.");
  }
  return session(sandbox, { ...shellRequest(size()), user }, apiUrl);
}

function keyboard({ client, sandbox, id }: Session, failed: (error: unknown) => void) {
  const input = new ShellInput(id, () => client.commandInput(sandbox), failed);
  const keys = (bytes: Buffer) => input.keys(bytes);
  const resize = () => input.resize(size());
  const wasRaw = process.stdin.isRaw;
  process.stdin.setRawMode(true);
  process.stdin.on("data", keys);
  process.stdout.on("resize", resize);
  resize();
  return () => {
    input.close();
    process.stdout.off("resize", resize);
    process.stdin.off("data", keys);
    process.stdin.pause();
    process.stdin.setRawMode(wasRaw);
  };
}

async function session(sandbox: number, request: SandboxRun, apiUrl?: string) {
  const client = await Client.open({ apiUrl });
  const { run, spec, branched_from } = await client.sandbox(sandbox);
  if (
    run.state.kind !== "running" ||
    branched_from?.recording_ns === null ||
    spec.entrypoint !== null ||
    spec.command.length
  ) {
    throw new DvmError("Choose a running computer that accepts commands");
  }
  const id = await client.commandInput(sandbox).run(request);
  const call = { client, sandbox, id };
  const cancel = new AbortController();
  const stop = () => cancel.abort();
  process.once("SIGHUP", stop);
  process.once("SIGTERM", stop);
  process.stdout.on("error", stop);
  let ended = false;
  let detach: (() => void) | undefined;

  async function receive() {
    let connected = false;
    const output = client.commandOutput(
      sandbox,
      id,
      async (bytes, stream) => {
        if (stream === "stderr" && request.stdin) return;
        connected = true;
        const destination = process[stream];
        if (!destination.write(bytes)) {
          await once(destination, "drain", { signal: cancel.signal });
        }
      },
      cancel.signal,
    );
    for await (const event of client.events(run.id, cancel.signal)) {
      if (event.kind === "run" && event.run.id === run.id && event.run.ended_at !== null) {
        throw new DvmError("The computer stopped");
      }
      if (event.kind !== "call" || event.run !== run.id || event.call.id !== id) continue;
      const { answers, outcome } = event.call;
      if (answers) await output.through(answers);
      if (!outcome) continue;
      ended = true;
      if (request.stdin && !connected) {
        throw new DvmError("Could not start the terminal. Check the guest user and /bin/bash or /bin/sh.");
      }
      if (outcome.kind !== "exited") {
        throw new DvmError(outcome.kind === "failed" ? outcome.message : "Command did not exit");
      }
      return outcome.code;
    }
    return 1;
  }

  try {
    if (!request.stdin) return await receive();
    const input = new Promise<never>((_, reject) => {
      detach = keyboard(call, reject);
    });
    return await Promise.race([input, receive()]);
  } finally {
    detach?.();
    stop();
    process.off("SIGHUP", stop);
    process.off("SIGTERM", stop);
    process.stdout.off("error", stop);
    if (!ended && request.stdin) await client.commandInput(sandbox).closeStdin(id);
  }
}
