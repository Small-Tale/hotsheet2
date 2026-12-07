import { expect, test } from '@playwright/test';

import { expectUnclippedPromptShadow } from './prompt-shadow';

test('catalog halt prompt wires all actions and fits a phone viewport (HS2-E6KAWY)', async ({ page }) => {
  await page.goto('/ux-demo?component=halted-session-popup');
  const popup = page.getByRole('dialog', { name: 'AI session halted' });
  await expect(popup.locator('.notification-card__identity')).toContainText('Claude main worker');
  await expect(popup.locator('.notification-card__project')).toContainText('Hot Sheet demo');
  await expect(popup.locator('.notification-card__details')).toContainText('Selected model is at capacity');
  await expectUnclippedPromptShadow(popup);
  await page.screenshot({ path: test.info().outputPath('halted-session-card-wide.png') });
  for (const action of ['Open session', 'Dismiss', 'Pause Notifications']) {
    await expect(popup).toBeVisible();
    await popup.getByRole('button', { name: action, exact: true }).click();
    await expect(popup).toHaveCount(0);
    await page.getByRole('button', { name: 'Show Halted Session', exact: true }).click();
  }
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(popup).toBeInViewport({ ratio: 1 });
  await expect(popup.getByRole('button', { name: 'Pause Notifications', exact: true })).toBeInViewport({ ratio: 1 });
  await page.screenshot({ path: test.info().outputPath('halted-session-card-phone.png') });
});

test('catalog question prompt shows each question above its choices and answers locally (HS2-VYE8TW)', async ({
  page,
}) => {
  await page.goto('/ux-demo?component=halted-session-popup');
  await page.getByRole('button', { name: 'Show Question', exact: true }).click();
  const popup = page.getByRole('dialog', { name: 'AI waiting for your answer' }),
    long = 'When the status pills wrap at a narrow sidebar width, which pill should come first in the row?';
  await expect(popup.getByRole('radiogroup', { name: long })).toBeVisible();
  await expect(popup.getByRole('group', { name: 'Which checks should run?' })).toBeVisible();
  await expect(popup.getByRole('textbox', { name: 'Any details?' })).toBeVisible();
  await expectUnclippedPromptShadow(popup);
  await popup.getByRole('radio', { name: 'CI first' }).check();
  await popup.getByRole('button', { name: 'Send Answer', exact: true }).click();
  await expect(popup).toHaveCount(0);
  await expect(page.locator('[data-demo-event]')).toContainText('Answer sent');
  await page.getByRole('button', { name: 'Show Halted Session', exact: true }).click();
  await expect(page.getByRole('dialog', { name: 'AI session halted' })).toBeVisible();
});
