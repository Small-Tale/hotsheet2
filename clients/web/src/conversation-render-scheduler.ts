/**
 * Limit app-root rendering during output streams while keeping conversation state current.
 * `schedule` renders within `intervalMs` (HS2-0PFQ8V). `defer` renders within `deferMs`, for changes
 * already shown without the app render, such as streamed text written into its own bubble
 * (HS2-G2AN7J); an earlier pending render always wins.
 */
export function createConversationRenderScheduler(render: () => void, intervalMs = 80, deferMs = 1_000) {
  let timer: ReturnType<typeof setTimeout> | undefined,
    due = Number.POSITIVE_INFINITY;
  const clear = () => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    due = Number.POSITIVE_INFINITY;
  };
  const flush = () => {
    if (timer === undefined) return;
    clear();
    render();
  };
  const within = (delayMs: number) => {
    const at = Date.now() + delayMs;
    if (timer !== undefined && due <= at) return;
    clear();
    due = at;
    timer = setTimeout(flush, delayMs);
  };
  const schedule = () => {
    within(intervalMs);
  };
  const defer = () => {
    within(deferMs);
  };
  const immediate = () => {
    clear();
    render();
  };
  return { schedule, defer, flush, immediate };
}
