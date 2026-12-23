import { randomUUID } from 'node:crypto';
import { expect, test, type Page } from '@playwright/test';

import { admin, loginViaApi } from '../helpers/app.js';

type Person = { id: string; username: string; role: 'admin' | 'user'; has_password: boolean; sso_name: string | null };

const window_ = (page: Page) => page.getByRole('dialog').filter({ has: page.locator('#user-role') });
const people = async (page: Page): Promise<Person[]> => (await page.request.get('/api/users')).json();

/** An account of this test only, and the page of Settings that lists it. */
async function openWith(page: Page) {
  await loginViaApi(page.context(), admin);
  const name = `listener-${randomUUID().slice(0, 8)}`;
  expect((await page.request.post('/api/users/create', { data: { username: name, password: 'a-decent-password' } })).ok()).toBe(true);
  await page.goto('/settings?tab=users');
  await expect(page.getByRole('button', { name: `Manage ${name}` })).toBeVisible();
  return name;
}
const manage = (page: Page, name: string) => page.getByRole('button', { name: `Manage ${name}`, exact: true });

test('a list that did not come is no empty household', async ({ page }) => {
  await loginViaApi(page.context(), admin);
  let answer: 'hold' | 'fail' | 'ok' = 'fail';
  await page.route('**/api/users', (route) => answer === 'fail' ? route.fulfill({ status: 503 }) : route.fallback());
  await page.goto('/settings?tab=users');
  const section = page.getByRole('region', { name: 'Household users' });
  await expect(section.getByRole('alert')).toHaveText('Couldn’t load household users');
  await expect(section).not.toContainText(/No users found|accounts?\b/);
  const row = await section.locator('[data-focus-list]').boundingBox();
  await expect(section.getByRole('button', { name: /^Manage/ })).toHaveCount(0);
  answer = 'ok';
  await section.getByRole('button', { name: 'Retry' }).click();
  await expect(manage(page, admin.username)).toBeVisible();
  // The rows begin where the reason stood.
  expect((await section.locator('[data-focus-list]').boundingBox())!.y).toBe(row!.y);
});

test('a role changes once, in its place, and the rows stay when the list cannot be read again', async ({ page }) => {
  const name = await openWith(page);
  const asked: unknown[] = [];
  let release = () => {};
  const held = new Promise<void>((resolve) => { release = resolve; });
  await page.route('**/api/users/role', async (route) => { asked.push(route.request().postDataJSON()); await held; await route.fallback(); });
  await page.route('**/api/users', (route) => route.fulfill({ status: 503 }));
  await manage(page, name).click();
  const dialog = window_(page), role = dialog.locator('#user-role'), end = dialog.locator('#user-delete');
  const before = [await role.boundingBox(), await end.boundingBox()];
  await role.click();
  await role.click({ force: true });
  await expect(dialog.getByRole('status')).toHaveText('Saving...');
  expect([await role.boundingBox(), await end.boundingBox()]).toEqual(before);
  release();
  await expect(role).toHaveAccessibleName('Make user');
  expect([await role.boundingBox(), await end.boundingBox()]).toEqual(before);
  await page.keyboard.press('Escape');
  await expect(manage(page, name)).toBeFocused();
  await expect(page.getByText('Role updated · The list may be old.')).toBeVisible();
  // Asking again asks for the list and never for the change.
  await page.unroute('**/api/users');
  await page.getByRole('button', { name: 'The list may be old. Retry' }).click();
  await expect(page.getByRole('button', { name: 'Add user', exact: true })).toBeVisible();
  expect(asked).toHaveLength(1);
  expect((await people(page)).find((user) => user.username === name)?.role).toBe('admin');
});

test('an account is deleted only by the button that names it', async ({ page }) => {
  const name = await openWith(page);
  const asked: string[] = [];
  page.on('request', (request) => { if (request.url().endsWith('/api/users/delete')) asked.push(request.method()); });
  await manage(page, name).click();
  const dialog = window_(page), red = dialog.locator('#user-delete');
  const question = page.getByRole('dialog').filter({ hasText: `Delete ${name}?` }).last();
  // Two quick presses only ask.
  await red.dblclick();
  await expect(question).toContainText('The music in its folders stays.');
  await page.waitForTimeout(600);
  // Enter answers nothing.
  await page.keyboard.press('Enter');
  await expect(question).toBeVisible();
  await question.getByRole('button', { name: 'Cancel' }).click();
  await expect(question).toHaveCount(0);
  await expect(red).toBeFocused();
  expect(asked).toHaveLength(0);

  // A refusal is told where it was asked for, and the account stays.
  await page.route('**/api/users/delete', (route) => route.fulfill({ status: 409, json: { message: 'Close the running download first', code: 409 } }), { times: 1 });
  await page.waitForTimeout(600);
  await red.click();
  await page.waitForTimeout(600);
  await question.getByRole('button', { name: 'Delete', exact: true }).click();
  await expect(dialog.getByRole('alert')).toBeVisible();
  expect((await people(page)).some((user) => user.username === name)).toBe(true);

  await red.click();
  await page.waitForTimeout(600);
  await question.getByRole('button', { name: 'Delete', exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(manage(page, name)).toHaveCount(0);
  await expect(page.getByText('User deleted successfully')).toBeVisible();
  expect((await people(page)).some((user) => user.username === name)).toBe(false);
});

test('the own account is not deleted and has no password reset here', async ({ page }) => {
  await openWith(page);
  await manage(page, admin.username).click();
  const dialog = window_(page);
  await expect(dialog.getByText('You can’t delete the account you’re signed in with. Another admin can.')).toBeVisible();
  await expect(dialog.locator('#user-delete')).toHaveCount(0);
  await expect(dialog.locator('input')).toHaveCount(0);
  const own = (await people(page)).find((user) => user.username === admin.username)!;
  const refused = await page.request.delete('/api/users/delete', { data: { user_id: own.id } });
  expect(refused.status()).toBe(409);
  expect(await refused.text()).toContain('You cannot delete the account you are signed in with');
});

test('a password that was typed is gone once its window is closed', async ({ page }) => {
  const name = await openWith(page);
  await manage(page, name).click();
  await page.locator('#reset-user-password').fill('a-typed-secret');
  await page.keyboard.press('Escape');
  await manage(page, name).click();
  await expect(page.locator('#reset-user-password')).toHaveValue('');
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Add user', exact: true }).click();
  await expect(page.locator('#new-user-password')).toHaveValue('');
});

for (const locale of ['de', 'ru', 'en']) {
  test(`five people fit a narrow phone in ${locale}`, async ({ page, baseURL }) => {
    await loginViaApi(page.context(), admin);
    await page.context().addCookies([{ name: 'soulbeet_locale', value: locale, url: baseURL! }]);
    await page.setViewportSize({ width: 320, height: 700 });
    const [own] = await people(page);
    const some = ['two', 'a-name-that-is-much-longer-than-its-row-on-a-phone', 'four', 'five'].map((username, n): Person => ({
      id: `made-up-${n}`, username, role: 'user', has_password: n !== 1, sso_name: n === 1 ? 'kitchen@home' : null,
    }));
    await page.route('**/api/users', (route) => route.fulfill({ json: [own, ...some] }));
    await page.goto('/settings?tab=users');
    const rows = page.locator('[data-focus-row]');
    await expect(rows).toHaveCount(5);
    const buttons = await rows.getByRole('button').evaluateAll((all) => all.map((el) => { const box = el.getBoundingClientRect(); return [box.right, box.width, box.height]; }));
    expect(buttons).toHaveLength(5);
    for (const button of buttons) expect(button).toEqual(buttons[0]);
    for (const [, width, height] of buttons) expect(Math.min(width!, height!)).toBeGreaterThanOrEqual(44);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320);
    // Heading and button share one line.
    const heading = page.locator('section').filter({ has: rows }).locator('h2');
    const add = (await page.locator('#add-user').boundingBox())!, head = (await heading.boundingBox())!;
    expect(head.x + head.width).toBeLessThanOrEqual(add.x);
    expect(Math.abs(head.y + head.height / 2 - add.y - add.height / 2)).toBeLessThanOrEqual(1);
  });
}
