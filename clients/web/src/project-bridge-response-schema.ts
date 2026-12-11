import * as z from 'zod/v3';

// The CLI emits unsigned 32-bit store schema versions in its compatibility report.
const unsignedVersion = z.number().int().nonnegative().max(0xffff_ffff);

export const cliCompatibilitySchema = z.object({
  generation: z.string(),
  setup_assets_fingerprint: z.string().optional(),
  store_schema: z.object({ min: unsignedVersion, max: unsignedVersion, creates: unsignedVersion }),
  selected_store_schema: unsignedVersion.nullish(),
});

export const instanceInfoSchema = z.object({
  pid: z.number().int().positive().max(0xffff_ffff),
  url: z
    .string()
    .url()
    .regex(/^https?:\/\//),
  secret: z.string().min(1),
  started_at: z.string().optional(),
});

export type CliCompatibility = z.infer<typeof cliCompatibilitySchema>;
export type InstanceInfo = z.infer<typeof instanceInfoSchema>;
