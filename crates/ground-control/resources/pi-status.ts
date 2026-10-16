/**
 * Ground Control status for pi: reports each session's steps to
 * `ground-control hook pi <step>`, which keeps them where the app reads
 * them. Installed by `ground-control hooks install`.
 *
 * Adapted from workmux's resources/pi/extensions/workmux-status.ts
 * (https://github.com/raine/workmux), MIT License,
 * Copyright (c) 2025 workmux contributors.
 */

import { spawn } from "node:child_process";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

type AssistantState = { stopReason?: string; errorMessage?: string };

// Replaced with the binary's path at install time.
const GROUND_CONTROL = "__GROUND_CONTROL__";

// Runs the hook with the step's JSON on stdin; resolves with an exit code
// and never throws, so a missing binary can't get in pi's way.
function report(step: string, cwd: string): Promise<number> {
  return new Promise((resolve) => {
    try {
      const child = spawn(GROUND_CONTROL, ["hook", "pi", step], {
        cwd,
        shell: false,
        stdio: ["pipe", "ignore", "ignore"],
      });
      child.on("error", () => resolve(1));
      child.on("close", (code) => resolve(code ?? 1));
      child.stdin.on("error", () => {});
      child.stdin.end(JSON.stringify({ cwd }));
    } catch {
      resolve(1);
    }
  });
}

export default function (pi: ExtensionAPI) {
  let sessionActive = false;
  let parentWorking = false;
  let activeCount: number | undefined;
  let unsubscribe: (() => void) | undefined;
  let writes = Promise.resolve();
  let lastStep: string | undefined;
  let cwd = process.cwd();

  function send(step: string) {
    const deduplicate = activeCount !== undefined;
    // Event bus callbacks aren't awaited by pi: serialize reports so an
    // older one can't land after a newer one.
    writes = writes.then(async () => {
      if (deduplicate && step === lastStep) return;
      lastStep = (await report(step, cwd)) === 0 ? step : undefined;
    });
    return writes;
  }

  function isWorking() {
    return parentWorking || (activeCount ?? 0) > 0;
  }

  function reportActivity() {
    return send(isWorking() ? "agent_start" : "agent_settled");
  }

  function latestAssistantWasAborted(ctx: ExtensionContext) {
    const branch = ctx.sessionManager.getBranch() as Array<{
      type?: string;
      message?: AssistantState & { role?: string };
    }>;
    for (let index = branch.length - 1; index >= 0; index--) {
      const entry = branch[index];
      if (entry?.type !== "message" || entry.message?.role !== "assistant") {
        continue;
      }
      return (
        entry.message.stopReason === "aborted" ||
        (entry.message.stopReason === "error" &&
          /\boperation was aborted\b/i.test(entry.message.errorMessage ?? ""))
      );
    }
    return false;
  }

  pi.on("session_start", async (_event, ctx) => {
    unsubscribe?.();
    sessionActive = false;
    await writes;
    activeCount = undefined;
    lastStep = undefined;
    cwd = ctx.cwd;
    parentWorking = !ctx.isIdle();
    await send("session_start");
    sessionActive = true;
    // Subagents count as work, as in workmux.
    unsubscribe = pi.events.on("suba:activity", (data) => {
      if (!sessionActive || !data || typeof data !== "object") return;
      const count = (data as { activeCount?: unknown }).activeCount;
      if (typeof count !== "number" || !Number.isSafeInteger(count) || count < 0) return;
      activeCount = count;
      return reportActivity();
    });
    pi.events.emit("suba:activity:request", {});
    await writes;
  });

  pi.on("input", async (event, ctx) => {
    if (!sessionActive || event.source === "extension" || !event.text.trim()) return;
    cwd = ctx.cwd;
    if (isWorking()) await send("agent_start");
  });

  pi.on("agent_start", async () => {
    if (!sessionActive) return;
    parentWorking = true;
    await send("agent_start");
  });

  pi.on("agent_settled", async (_event, ctx) => {
    if (!sessionActive) return;
    const wasAborted = latestAssistantWasAborted(ctx);
    parentWorking = !ctx.isIdle() || wasAborted;
    if (activeCount !== undefined) {
      await reportActivity();
    } else if (!wasAborted) {
      await send("agent_settled");
    }
  });

  pi.on("session_shutdown", async () => {
    unsubscribe?.();
    unsubscribe = undefined;
    sessionActive = false;
    await send("session_shutdown");
    await writes;
  });
}
