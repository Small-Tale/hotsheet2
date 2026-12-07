import type { DemoModule } from './demo-module';
import { JobsDemo, resetJobsDemo } from './jobs-demo';

/**
 * The job summary's catalog entry. Each list row is a job summary, so it shares the jobs list's
 * demo and jobs-demo.tsx wires both (split out by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: { 'job-summary': { Demo: JobsDemo, catalogExamples: true, reset: resetJobsDemo } },
};
