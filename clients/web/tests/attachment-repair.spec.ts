import { expect, test } from '@playwright/test';

import type { AttachmentRepairPlan, AttachmentRepairRequest, TicketStoreSyncReport } from '../src/api';
import { mockLayeredProjects, projects } from './layered-projects-fixture';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';

test('reviews, rechecks a stale approval and explicitly applies an unpublished attachment repair (HS2-VYPTN0)', async ({
  page,
}) => {
  const { id } = projects.source;
  const source = 'git-source';
  const backup = '/backups/synthetic-ticket-store-before-attachment-repair.git';
  const blob = {
    path: 'attachments/01ARZ3NDEKTSV4RRFFQ69G5FAV/synthetic-reference-image-with-a-long-filename.webp',
    object_id: 'a'.repeat(40),
    size: 108_000_000,
    sha256: 'b'.repeat(64),
  };
  const requests: AttachmentRepairRequest[] = [];
  let confirmCount = 0;
  let applied = false;
  await mockLayeredProjects(page);
  await page.route(`**/checkouts/${id}/repository/sync`, (route) => {
    const report: TicketStoreSyncReport = {
      checkout_id: id,
      stores: [
        {
          connection_id: source,
          label: 'Synthetic Tickets',
          locator: '/work/source.hs2',
          health: {
            state: applied ? 'pending' : 'rejected',
            syncing: false,
            incoming_commits: 0,
            unpublished_commits: 2,
            consecutive_failures: applied ? 0 : 1,
            oversized: applied ? [] : [{ path: blob.path, bytes: blob.size, limit_bytes: 104_857_600 }],
          },
        },
      ],
    };
    return route.fulfill({ json: report });
  });
  await page.route(`**/checkouts/${id}/repository/attachment-repair`, (route) => {
    const request = route.request().postDataJSON() as AttachmentRepairRequest;
    requests.push(request);
    if (request.action === 'preview') {
      const plan: AttachmentRepairPlan = {
        inventory: {
          branch: 'refs/heads/main',
          publication_remote: 'origin',
          publication_ref: 'refs/heads/main',
          publication_destination: 'Local Git repository',
          local_head: 'a'.repeat(40),
          upstream_head: 'c'.repeat(40),
          limit_bytes: 104_857_600,
          blobs: [blob],
        },
        candidate_head: 'd'.repeat(40),
        candidate_tree: 'e'.repeat(40),
        converted: [blob],
        confirmation: `synthetic-review-${confirmCount}`,
      };
      return route.fulfill({ json: { status: 'preview', plan } });
    }
    if (confirmCount++ === 0)
      return route.fulfill({ status: 409, json: { error: 'The review changed. Open a fresh preview.' } });
    applied = true;
    return route.fulfill({
      json: { status: 'applied', result: { old_head: 'a'.repeat(40), new_head: 'd'.repeat(40) } },
    });
  });
  await page.setViewportSize({ width: 1280, height: 844 });
  await page.goto('/');
  await openMockedProject(page);
  const banner = page.locator('[data-component="ticket-store-sync-banner"]');
  const open = banner.getByRole('button', { name: 'Review Attachment Repair…' });
  const dialog = page.getByRole('dialog', { name: 'Review Attachment Repair' });
  await open.click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(open).toBeFocused();
  expect(requests).toEqual([]);

  await open.click();
  const backupField = dialog.getByRole('textbox', { name: 'New Mirror Backup Path' });
  const preview = dialog.getByRole('button', { name: 'Preview Repair' });
  const apply = dialog.getByRole('button', { name: 'Back Up and Apply Repair' });
  const ready = dialog.getByRole('checkbox', { name: 'The remote and collaborators can use Git LFS' });
  await backupField.fill(backup);
  await preview.click();
  await expect(dialog).toContainText(blob.sha256);
  await expect(dialog).toContainText(backup);
  for (const [pass, width] of [1280, 900, 390, 1280].entries()) {
    await page.setViewportSize({ width, height: 844 });
    await waitForSettledMotion(page);
    await expect(dialog).toBeVisible();
    const box = await dialog.boundingBox();
    expect(box && box.x >= 0 && box.x + box.width <= width + 0.5).toBe(true);
    await dialog.screenshot({ path: `target/visual-captures/hs2-vyptn0-${pass}-${width}.png` });
    if (width === 390) {
      await ready.scrollIntoViewIfNeeded();
      await waitForSettledMotion(page);
      await expect(ready).toBeInViewport();
      await expect(dialog.getByText(blob.sha256, { exact: true })).toBeInViewport();
      await expect(apply).toBeInViewport();
      await dialog.screenshot({ path: 'target/visual-captures/hs2-vyptn0-2-390-review-end.png' });
      await page.emulateMedia({ colorScheme: 'dark' });
      await waitForSettledMotion(page);
      await page.screenshot({ path: 'target/visual-captures/hs2-vyptn0-2-390-dark.png' });
      await page.emulateMedia({ colorScheme: 'light' });
      await dialog.getByText('Synthetic Tickets', { exact: true }).scrollIntoViewIfNeeded();
    }
  }
  await apply.click();
  expect(requests).toEqual([{ action: 'preview', source, backup }]);
  await ready.check();
  await apply.click();
  await expect(dialog).toContainText('Open a fresh preview.');
  await expect(backupField).toHaveValue(backup);
  await preview.click();
  await expect(ready).not.toBeChecked();
  await ready.check();
  await apply.click();
  await expect(dialog.getByText('Local Repair Applied')).toBeVisible();
  await expect(banner).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(dialog).toHaveCount(0);
  expect(requests).toEqual([
    { action: 'preview', source, backup },
    { action: 'apply', source, backup, confirmation: 'synthetic-review-0', collaborators_can_use_lfs: true },
    { action: 'preview', source, backup },
    { action: 'apply', source, backup, confirmation: 'synthetic-review-1', collaborators_can_use_lfs: true },
  ]);
});
