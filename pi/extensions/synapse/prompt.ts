import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
// synapse
import { run } from "./command.ts";

export function prompt(pi: ExtensionAPI, command: string, root: string): void {
  if (process.env.SYNAPSE_PROMPT_RECALL !== "1") return;

  let opening = false;
  pi.on("session_start", (event) => {
    opening = event.reason === "startup" || event.reason === "new";
  });
  pi.on("before_agent_start", async (event) => {
    if (!opening || event.messageType !== "user") return;
    opening = false;
    const request = await run(command, ["prompt"], {
      cwd: root,
      input: JSON.stringify({ cwd: root, prompt: event.prompt.slice(0, 2048) }),
      timeout: 500,
    });
    if (!request.ok || request.out.trim().length === 0) return;
    return { message: { customType: "synapseprompt", content: request.out.trim(), display: false } };
  });
}
