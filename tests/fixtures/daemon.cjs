const fs = require('node:fs');
const { join } = require('node:path');
const { SAND_DATA_ROOT, SAND_CLIENT_APP_VERSION, SAND_PACKAGED, ELECTRON_RUN_AS_NODE } = process.env;
const { DISPLAY, WAYLAND_DISPLAY } = process.env;

// Neither output stream should be forwarded to the service journal.
console.log('fixture-daemon-stdout');
console.error('fixture-daemon-stderr');
process.on('SIGTERM', () => {
  fs.writeFileSync(join(SAND_DATA_ROOT, 'stopped'), String(process.pid));
  process.exit(0);
});
process.once('message', (bootstrap) => {
  const name = join(SAND_DATA_ROOT, 'local-exec-daemon.json');
  fs.writeFileSync(name + '.tmp', JSON.stringify({
    pid: process.pid, bootstrap,
    env: { SAND_DATA_ROOT, SAND_CLIENT_APP_VERSION, SAND_PACKAGED, ELECTRON_RUN_AS_NODE, DISPLAY, WAYLAND_DISPLAY },
  }));
  fs.renameSync(name + '.tmp', name);
});

// Stay alive after IPC disconnect long enough to observe SIGTERM.
process.once('disconnect', () => setTimeout(() => process.exit(1), 2_000));
setTimeout(() => process.exit(1), 100_000);
