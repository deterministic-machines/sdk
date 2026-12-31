import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer, type IncomingMessage } from "node:http";
import { test } from "node:test";
import { Client, InvalidRequestError, Sandbox, type api } from "../src/index.ts";

function run(evaluation?: api.Evaluation): api.Run {
  return {
    id: 1, state: { kind: "exited", code: 1 }, runner: "runner", created_at: 0, started_at: 0, ended_at: 0, cost: 0,
    has_timeline: true, inspectable: true, branchable: true, outdated: false, version: 2, spec_version: 0,
    ...(evaluation && { evaluation }),
  };
}

async function body(request: IncomingMessage): Promise<string> {
  let text = "";
  for await (const chunk of request) text += chunk;
  return text;
}

test("an evaluation is put as given, read back, and kept apart from the exit code", async (t) => {
  const put: unknown[] = [];
  const server = createServer(async (request, response) => {
    const json = (value: unknown) => {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify(value));
    };
    switch (`${request.method} ${request.url}`) {
      case "GET /api/sandboxes/1":
        return json({
          id: 1,
          owner: null,
          spec: {
            name: "alpine", image: "alpine:3.20", entrypoint: null, command: ["true"],
            environment: [], cpus: 1, memory_mib: 1024, seed: 0, network: { mode: "public" },
            keep_running: false,
          },
          run: run(),
          branched_from: null,
        });
      case "PUT /api/sandboxes/1/evaluation": {
        const evaluation = JSON.parse(await body(request));
        put.push(evaluation);
        return json(run(evaluation));
      }
      default:
        assert.fail(`${request.method} ${request.url}`);
    }
  });
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address !== "string");
  const options = { apiUrl: `http://127.0.0.1:${address.port}`, apiKey: "dvm_test" };

  const client = await Client.open(options);
  assert.equal("evaluation" in (await client.sandbox(1)).run, false);
  const passed = { label: "tests", passed: true };
  assert.deepEqual(await client.setEvaluation(1, passed), run(passed));
  await assert.rejects(
    client.setEvaluation(1, { label: "tests" } as api.Evaluation),
    (e) => e instanceof InvalidRequestError && /passed/.test(e.message),
  );

  const sandbox = await Sandbox.connect(1, options);
  assert.equal(await sandbox.wait(), 1);
  const failed = { label: "tests", passed: false, detail: "2 failed\n\ttest_io" };
  const evaluated = await sandbox.setEvaluation(failed);
  assert.deepEqual([evaluated.state, evaluated.evaluation], [{ kind: "exited", code: 1 }, failed]);
  assert.deepEqual(put, [passed, failed]);
});
