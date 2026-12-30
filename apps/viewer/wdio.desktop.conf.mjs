export const config = {
  runner: "local",
  specs: ["./tests/desktop/**/*.e2e.mjs"],
  maxInstances: 1,
  logLevel: "warn",
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: { timeout: 120_000 },
  services: ["@wdio/tauri-service"],
  capabilities: [{
    browserName: "tauri",
    "tauri:options": { application: process.env.CAD_E2E_BINARY_PATH },
  }],
};
