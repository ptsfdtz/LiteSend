import { describe, expect, it } from "vitest";
import { deliveryTargets, finishAttempt, recordProgress } from "./delivery";
import type { Attempt } from "./delivery";
import type { Recipient, SendSummary } from "./types";

const recipients: Recipient[] = [2, 5, 9].map((row) => ({
  row, name: "样例" + row, email: row + "@example.com",
  department: null, qqGroupId: null, outcome: "interview",
}));
const attempt = (targets = recipients): Attempt => ({ targets, progress: new Map() });
const summary = { total: 3, sent: 1, failed: 2 };
const event = (index: number, success: boolean) => ({
  index, total: 3, success, error: null, ...recipients[index - 1],
});

describe("delivery and explicit retries", () => {
  it("uses the failed Excel rows in original order, even if progress was lost", () => {
    const first = finishAttempt(attempt(), { ...summary, failedRows: [9, 5] });
    const retry = deliveryTargets(recipients, [], first);
    expect(retry).toEqual(recipients.slice(1));
    const next = finishAttempt(attempt(retry), { total: 2, sent: 1, failed: 1, failedRows: [5] });
    expect(deliveryTargets(recipients, [], next)).toEqual([recipients[1]]);
    const done = finishAttempt(attempt([recipients[1]]), { total: 1, sent: 1, failed: 0 });
    expect(deliveryTargets(recipients, [], done)).toEqual([]);
    expect(deliveryTargets(recipients, [], null)).toEqual(recipients);
  });

  it("does not hide conflicts by filtering the retry", () => {
    const issues = [{ rows: [2, 5], reason: "邮箱重复" }];
    const result = finishAttempt(attempt(), { ...summary, failedRows: [5, 9] });
    expect(deliveryTargets(recipients, issues, null)).toEqual([]);
    expect(deliveryTargets(recipients, issues, result)).toEqual([]);
  });

  it("deduplicates progress and accepts complete legacy responses only", () => {
    const first = attempt();
    expect(recordProgress(first, event(3, false))).toBe(true);
    expect(recordProgress(first, event(3, true))).toBe(false);
    expect(recordProgress(first, { ...event(1, true), total: 2 })).toBe(false);
    expect(recordProgress(first, { ...event(1, true), index: 2 })).toBe(false);
    expect(finishAttempt(first, summary).status).toBe("unknown");
    recordProgress(first, event(1, true));
    recordProgress(first, event(2, false));
    expect(deliveryTargets(recipients, [], finishAttempt(first, summary))).toEqual(recipients.slice(1));
    expect(deliveryTargets(recipients, [], finishAttempt(attempt(), { total: 3, sent: 0, failed: 3 })))
      .toEqual(recipients);
  });

  it.each<SendSummary>([
    { ...summary, failedRows: [5, 5] },
    { ...summary, failedRows: [2, 10] },
    { ...summary, failedRows: [9] },
    { ...summary, sent: 2, failedRows: [5, 9] },
    { total: 2, sent: 0, failed: 2, failedRows: [5, 9] },
  ])("blocks a retry with an inconsistent result %j", (response) => {
    const result = finishAttempt(attempt(), response);
    expect(result.status).toBe("unknown");
    expect(deliveryTargets(recipients, [], result)).toEqual([]);
  });
});
