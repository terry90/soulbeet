import { defineConfig, devices } from '@playwright/test';
import { baseUrl } from './helpers/env.js';

// Retakes the pictures in ../screenshots against the local seeded stack
// (`./scripts/dev-seeded.sh reset --local-only --port 9765`) or the stub stack
// (`e2e/scripts/dev-stack.sh up`), then `npm run screenshots`.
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
        viewport: { width: 390, height: 844 },
        deviceScaleFactor: 2,
      },
    },
  ],
});
