import type { ImportResult, Recipient, SendProgress, SendSummary } from "./types";

export interface Attempt {
  targets: Recipient[];
  progress: Map<number, boolean>;
}

export type DeliveryResult =
  | { status: "complete"; failedRows: Set<number> }
  | { status: "unknown" };

export function deliveryTargets(
  recipients: Recipient[],
  issues: ImportResult["issues"],
  result: DeliveryResult | null,
) {
  // A conflict anywhere in the original list blocks even a narrowed retry.
  if (issues.length || result?.status === "unknown") return [];
  if (!result) return recipients;
  return recipients.filter(({ row }) => result.failedRows.has(row));
}

export function recordProgress(attempt: Attempt, event: SendProgress) {
  const recipient = attempt.targets[event.index - 1];
  if (!recipient || event.total !== attempt.targets.length ||
      recipient.email !== event.email || attempt.progress.has(recipient.row)) return false;
  attempt.progress.set(recipient.row, event.success);
  return true;
}

export function finishAttempt(attempt: Attempt, summary: SendSummary): DeliveryResult {
  const { targets, progress } = attempt;
  const { total, failed, sent } = summary;
  if (total !== targets.length || sent + failed !== total) return { status: "unknown" };

  // Older command results only include counts. Never guess which rows failed
  // from an incomplete stream of progress events.
  let rows = summary.failedRows;
  if (rows === undefined) {
    if (failed === 0) rows = [];
    else if (failed === total) rows = targets.map(({ row }) => row);
    else if (progress.size === total) {
      rows = targets.filter(({ row }) => progress.get(row) === false).map(({ row }) => row);
    }
  }
  if (!Array.isArray(rows) || rows.length !== failed) return { status: "unknown" };
  const failedRows = new Set(rows);
  if (failedRows.size !== failed || targets.filter(({ row }) => failedRows.has(row)).length !== failed) {
    return { status: "unknown" };
  }
  return { status: "complete", failedRows };
}
