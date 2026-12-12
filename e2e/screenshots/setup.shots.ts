// Configures the instance before the screenshot specs run. When running against
// the seeded dev stack (`scripts/dev-seeded.sh`, which enables dev autologin and
// already seeds slskd + Navidrome + folders), this skips re-provisioning so the
// seeded configuration stays intact.

import { expect, test } from '@playwright/test';
import { configureApp } from '../helpers/app.js';
import { stageOutside } from './stage.js';

test('configure slskd connection', async ({ page }) => {
  const outside = await stageOutside(page);
  const me = await page.request.get('/api/auth/me');
  if (!me.ok()) {
    await configureApp(page);
  }
  expect(outside).toEqual([]);
});
