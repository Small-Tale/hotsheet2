import type { DemoModule } from './demo-module';
import { JobsDemo, resetJobsDemo } from './jobs-demo';

/**
 * HS2-XNTFMT: the Job Inspector's catalog entry. Choosing a Job in the jobs list selects it into
 * the inspector, so it shares the jobs list's demo and jobs-demo.tsx wires both.
 */
export const demoModule: DemoModule = {
  entries: { 'job-inspector': { Demo: JobsDemo, catalogExamples: true, reset: resetJobsDemo } },
};
