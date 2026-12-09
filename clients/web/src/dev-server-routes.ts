/** Paths handled by the Hono development bridge instead of Vite's HTML/static middleware. The launch
 * screen's `server-start` route is listed too, or the dev page reads the application document as its
 * answer and falls back to the generic phase (HS2-EVNG66). */
export const devServerRouteExclude =
  /^(?!\/(?:ux-demo|__hotsheet\/(?:change-mux\/poll|checkouts|conversation-exports|dev\/latency|folders|projects|project-api|registered-projects|remote-auth|remote\/projects\/(?:open|migration-jobs)|remotes|server|server-start))(?:[/?]|$)).*/;
