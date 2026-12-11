import { expect, test } from "bun:test";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
// synapse
import { prompt } from "../extensions/synapse/prompt.ts";

test("opening recall runs once for a new session and skips resumed sessions", async () => {
  const root = await mkdtemp(join(tmpdir(), "synapseprompt"));
  const saved = process.env.SYNAPSE_PROMPT_RECALL;
  type Event = { reason?: string; messageType?: string; prompt?: string };
  const handlers = new Map<string, (event: Event) => unknown>();
  const pi = { on: handlers.set.bind(handlers) } as unknown as ExtensionAPI;
  const submit: Event = { messageType: "user", prompt: "release rules" };
  try {
    await writeFile(join(root, "prompt"), "console.log(JSON.parse(await Bun.stdin.text()).prompt);");
    delete process.env.SYNAPSE_PROMPT_RECALL;
    prompt(pi, process.execPath, root);
    expect(handlers.size).toBe(0);

    process.env.SYNAPSE_PROMPT_RECALL = "1";
    prompt(pi, process.execPath, root);
    const start = handlers.get("session_start")!;
    const before = handlers.get("before_agent_start")!;
    start({ reason: "startup" });
    expect(await before({ messageType: "custom" })).toBeUndefined();
    expect(await before(submit)).toEqual({
      message: { customType: "synapseprompt", content: "release rules", display: false },
    });
    expect(await before(submit)).toBeUndefined();
    start({ reason: "resume" });
    expect(await before(submit)).toBeUndefined();
    start({ reason: "new" });
    expect(await before(submit)).toBeDefined();
  } finally {
    if (saved === undefined) delete process.env.SYNAPSE_PROMPT_RECALL;
    else process.env.SYNAPSE_PROMPT_RECALL = saved;
    await rm(root, { recursive: true, force: true });
  }
});
