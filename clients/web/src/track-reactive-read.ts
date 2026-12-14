/** Keep an intentional getter read in its current reactive context. */
export function trackReactiveRead(value: unknown): unknown {
  return value;
}
