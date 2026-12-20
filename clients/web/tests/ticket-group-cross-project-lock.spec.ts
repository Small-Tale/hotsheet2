import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { capabilities } from './mobile-project-fixture';
import { mockProjectChannels } from './project-channels-fixture';

/**
 * HS2-1S8MTK: one Ticket groups merge or delete runs at a time across the app (docs/35 §35.5.1),
 * so while project Alpha deletes a group, project Beta's Merge and Delete entries wait with a reason
 * naming Alpha, and Beta's shell shows the running change, instead of looking enabled and silently
 * doing nothing. They are enabled again once Alpha's delete finishes. Every project and group here
 * is synthetic.
 */
const projects = [
  { id: 'alpha-project', root: '/work/alpha', name: 'Alpha' },
  { id: 'beta-project', root: '/work/beta', name: 'Beta' },
].map((item) => ({
  ...item,
  stores: [`${item.root}.hs2`],
  apiPath: `/__hotsheet/project-api/${encodeURIComponent(item.id)}`,
}));

const groupsOf: Record<string, { id: string; name: string; count: number }[]> = {
  'alpha-project': [
    { id: '01M7P6A000', name: 'Alpha launch', count: 0 },
    { id: '01M7P6B000', name: 'Alpha later', count: 0 },
  ],
  'beta-project': [
    { id: '01M7P6C000', name: 'Beta launch', count: 0 },
    { id: '01M7P6D000', name: 'Beta later', count: 0 },
  ],
};

function ticketPage() {
  return {
    items: [],
    counts: {
      total: 0,
      queued: 0,
      backlog: 0,
      archive: 0,
      trash: 0,
      open: 0,
      up_next: 0,
      active: 0,
      started: 0,
      completed_today: 0,
      completion_trend: [],
    },
  };
}

/** Route both projects; Alpha's group delete waits until the returned release is called. */
async function installProjects(page: Page) {
  await page.addInitScript(
    (roots) => {
      if (sessionStorage.getItem('hs2-1s8mtk-seeded')) return;
      sessionStorage.setItem('hs2-1s8mtk-seeded', 'true');
      localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
    },
    projects.map((item) => item.root),
  );
  let release!: () => void;
  const released = new Promise<void>((resolve) => (release = resolve));
  let deleteSeen!: () => void;
  const deleteRequested = new Promise<void>((resolve) => (deleteSeen = resolve));
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = decodeURIComponent(url.pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (request.postDataJSON() as { root: string }).root;
      const item = projects.find((candidate) => candidate.root === root);
      return item
        ? route.fulfill({ status: 201, json: item })
        : route.fulfill({ status: 404, json: { error: 'Unknown synthetic project' } });
    }
    if (path === '/__hotsheet/remotes') return route.fulfill({ json: [] });
    const item = projects.find((candidate) => path.startsWith(`/__hotsheet/project-api/${candidate.id}/`));
    if (!item) return path.startsWith('/__hotsheet/') ? route.fulfill({ status: 404, json: {} }) : route.continue();
    if (path.endsWith('/groups/delete') && request.method() === 'POST') {
      deleteSeen();
      await released;
      const { group } = request.postDataJSON() as { group: string };
      groupsOf[item.id] = defined(groupsOf[item.id]).filter((entry) => entry.id !== group);
      return route.fulfill({ json: { name: 'Alpha later', updated: 0 } });
    }
    if (path.endsWith('/groups') && request.method() === 'GET')
      return route.fulfill({ json: { groups: groupsOf[item.id], registry: true } });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: `${item.root}.hs2`,
            default: true,
            capabilities,
          },
        ],
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/tickets') && request.method() === 'GET') return route.fulfill({ json: ticketPage() });
    if (
      /\/(?:provider-connections|corrupt-tickets|commands|command-runs|views|terminals|permissions|connections|sessions)$/.test(
        path,
      )
    )
      return route.fulfill({ json: [] });
    return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'alpha-project' });
  await mockProjectChannels(page, { project: 'beta-project' });
  return { release, deleteRequested };
}

test('HS2-1S8MTK another project’s group change makes Merge and Delete wait with a reason, then frees them', async ({
  page,
  browserName,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const { release, deleteRequested } = await installProjects(page);
  await page.goto('/');
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    tab = (id: string) => strip.locator(`[data-tab-kind="project"][data-project-id="${id}"]`),
    settings = page.locator('[data-component="ticket-group-settings"]'),
    row = (name: string) => settings.locator('[data-group-row]').filter({ hasText: name }),
    banner = page.locator('[data-component="ticket-group-operation-banner"]');
  await expect(tab('alpha-project')).toBeVisible();
  await expect(tab('beta-project')).toBeVisible();

  const openGroups = async (id: string) => {
    await tab(id).click();
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
  };

  // Alpha starts a delete, held by the server.
  await openGroups('alpha-project');
  await row('Alpha later').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete group…' }).click();
  await page.locator('[data-confirmation-dialog="true"]').getByRole('button', { name: 'Delete group' }).click();
  await deleteRequested;
  await expect(banner).toContainText('Deleting Alpha later…');

  // Beta: the entries wait with Alpha's reason, and Beta's shell says what is running.
  await openGroups('beta-project');
  await expect(row('Beta launch')).toBeVisible();
  await expect(banner).toContainText('Deleting Alpha later in Alpha…');
  await expect(banner).toContainText('Group merges and deletes in this project wait until it finishes.');
  await row('Beta launch').click({ button: 'right' });
  const reason = 'Wait for the group change in Alpha to finish.';
  for (const name of ['Merge into…', 'Delete group…']) {
    const item = page.getByRole('menuitem', { name });
    await expect(item).toBeDisabled();
    await expect(item).toHaveAttribute('title', reason);
  }
  // Other entries stay usable.
  await expect(page.getByRole('menuitem', { name: 'Rename…' })).toBeEnabled();
  await page.screenshot({
    path: `target/visual-captures/hs2-1s8mtk-${browserName}-menu-light-1440.png`,
    animations: 'disabled',
  });
  await page.keyboard.press('Escape');
  // The banner across widths and both schemes, wide to narrow and back.
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [step, width] of [1440, 900, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      await expect(banner).toBeInViewport();
      await page.screenshot({
        path: `target/visual-captures/hs2-1s8mtk-${browserName}-banner-${scheme}-${step}-${width}.png`,
        animations: 'disabled',
      });
    }
  }
  await page.emulateMedia({ colorScheme: 'light' });

  // Alpha's delete finishes: Beta's entries are enabled again and the banner is gone.
  release();
  await expect(banner).toHaveCount(0);
  await row('Beta launch').click({ button: 'right' });
  for (const name of ['Merge into…', 'Delete group…']) await expect(page.getByRole('menuitem', { name })).toBeEnabled();
});
