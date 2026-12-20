#!/usr/bin/env node

import { parseArgs } from "node:util";

import { Client } from "./client.ts";
import { execute, shell } from "./cli-session.ts";
import { apiUrlOf } from "./connection.ts";
import { login } from "./login.ts";

const USAGE = `Usage: dvm COMMAND [--api-url URL]

  login [--no-browser]                    Sign in for the CLI and SDK
  ls                                      List recent computers
  shell ID [--user USER]                  Open an interactive terminal
  exec ID [--user USER] -- PROGRAM [ARG…] Run a command and return its exit code

Use the number shown in the dashboard. Shell and exec default to root.
Use DVM_API_URL to select a controller and DVM_API_KEY for unattended use.`;

function usage(message?: string): never {
  if (message) console.error("dvm:", message);
  console.error(USAGE);
  process.exit(2);
}

function parse(args: string[]) {
  try {
    return parseArgs({
      args,
      allowPositionals: true,
      options: {
        "api-url": { type: "string" },
        "no-browser": { type: "boolean" },
        user: { type: "string", short: "u" },
        help: { type: "boolean", short: "h" },
      },
    });
  } catch (error) {
    usage((error as Error).message);
  }
}

async function main(args: string[]): Promise<number> {
  const { values, positionals } = parse(args);
  const [command, number, ...rest] = positionals;
  const { user } = values;
  const apiUrl = apiUrlOf(values["api-url"]);
  if (values.help) {
    console.log(USAGE);
    return 0;
  }
  if (values["no-browser"] && command !== "login") usage();
  if (user !== undefined && (!user || !["shell", "exec"].includes(command ?? ""))) usage();
  if (command === "login" && number === undefined) {
    await login({ apiUrl, openBrowser: !values["no-browser"] });
    return 0;
  }
  if (command === "ls" && number === undefined) {
    const client = await Client.open({ apiUrl });
    const { sandboxes } = await client.sandboxes();
    console.log("ID\tSTATE\tNAME\tIMAGE");
    const label = (text: string) => text.replace(/\p{Cc}/gu, " ");
    for (const { id, run, spec } of sandboxes) {
      console.log([id, run.state.kind, label(spec.name), label(spec.image)].join("\t"));
    }
    return 0;
  }
  const id = Number(number);
  if (!number || !/^[1-9][0-9]*$/.test(number) || !Number.isSafeInteger(id)) usage();
  if (command === "exec" && rest.length) return execute(id, rest, user, apiUrl);
  if (rest.length) usage();
  if (command === "shell") return shell(id, user, apiUrl);
  usage();
}

try {
  process.exitCode = await main(process.argv.slice(2));
} catch (error) {
  console.error("dvm:", (error as Error).message);
  process.exitCode = 1;
}
