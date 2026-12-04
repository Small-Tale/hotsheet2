import { expect, type Locator } from '@playwright/test';

/**
 * Open a repeating schedule form's collapsed Time Range disclosure (HS2-ZRRBCP), where Starts, Start Time, Ends On,
 * Time Zone, Max Runs and Exclude Dates live. Opening an open one changes nothing.
 */
export async function openTimeRange(form: Locator): Promise<Locator> {
  const range = form.locator('[data-schedule-time-range]');
  if (!(await range.evaluate((element) => (element as HTMLDetailsElement).open)))
    await range.locator('summary').click();
  await expect(range).toHaveAttribute('open', '');
  return range;
}
