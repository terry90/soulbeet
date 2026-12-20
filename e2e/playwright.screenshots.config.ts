import { defineConfig, devices } from '@playwright/test';
import { baseUrl } from './helpers/env.js';

// Use the seeded library and mock Navidrome from scripts/dev-seeded.sh.
export default defineConfig({
  testDir: '.',
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [['list']],
  timeout: 180_000,
  expect: { timeout: 15_000 },
  use: { baseURL: baseUrl },
  projects: [
    {
      name: 'setup',
      testMatch: /screenshots\/setup\.shots\.ts/,
      use: { ...devices['Desktop Chrome'] },
    },
    {
      name: 'desktop',
      dependencies: ['setup'],
      testMatch: /screenshots\/desktop\.shots\.ts/,
      use: { ...devices['Desktop Chrome'], viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 },
    },
    {
      name: 'mobile',
      dependencies: ['setup'],
      testMatch: /screenshots\/mobile\.shots\.ts/,
      use: {
        ...devices['iPhone 14'],
        browserName: 'chromium',
        viewport: { width: 390, height: 780 },
        deviceScaleFactor: 2,
      },
    },
  ],
});
