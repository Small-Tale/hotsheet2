import type { Page } from '@playwright/test';

/**
 * Open Project Settings › Milestones, the one milestone surface since the sidebar's Milestones view
 * was removed (HS2-5528EM). A phone opens Settings from its own entry and may need a tap.
 */
export async function openMilestoneSettings(page: Page, { tap = false }: { tap?: boolean } = {}) {
  const navigation = page.getByRole('navigation', { name: 'Project Settings' });
  if (!(await navigation.isVisible())) {
    const settings = page.getByLabel('Settings View');
    await (tap ? settings.tap() : settings.click());
  }
  const milestones = navigation.getByRole('button', { name: 'Milestones', exact: true });
  await (tap ? milestones.tap() : milestones.click());
  return page.getByRole('region', { name: 'Milestones Settings' });
}

/** A Settings › Milestones card by milestone id (HS2-0QGM8S). */
export const milestoneSettingsCard = (page: Page, id: string) => page.locator(`[data-settings-card-id="${id}"]`);
