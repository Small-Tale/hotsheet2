/** Paths handled by the Hono development bridge instead of Vite's HTML/static middleware. */
export const devServerRouteExclude =
  /^(?!\/(?:ux-demo|__hotsheet\/(?:change-mux\/poll|checkouts|conversation-exports|dev\/latency|folders|projects|project-api|registered-projects|remote-auth|remote\/projects\/(?:open|migration-jobs)|remotes|server))(?:[/?]|$)).*/;
