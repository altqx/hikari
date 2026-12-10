use std::fs;
use std::path::{Path, PathBuf};

pub const PLUGIN_ID: &str = "demo-panel";

const PANEL_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8">
  <title>Hikari Demo Panel</title>
  <style>
    html, body {
      margin: 0;
      padding: 0;
      width: 100%;
      height: 100%;
      background: #224466;
      color: var(--hikari-text, #eceff4);
      font-family: system-ui, sans-serif;
      box-sizing: border-box;
    }
    .wrap {
      padding: 14px;
      display: flex;
      flex-direction: column;
      gap: 10px;
    }
    .card {
      background: var(--hikari-surface, #22242e);
      border: 1px solid var(--hikari-border, #343846);
      border-radius: 6px;
      padding: 10px;
    }
    input {
      background: var(--hikari-bg, #181920);
      color: var(--hikari-text, #eceff4);
      border: 1px solid var(--hikari-border, #343846);
      padding: 6px 8px;
      border-radius: 4px;
    }
    .swatch {
      height: 80px;
      background: #224466;
      border: 1px solid var(--hikari-accent, #6aa6ff);
      border-radius: 4px;
    }
  </style>
</head>
<body>
  <div class="wrap">
    <div class="card">
      <strong>Hikari Full-Trust Panel</strong>
      <div id="status">Booting...</div>
      <div id="theme-info"></div>
    </div>
    <input id="editor" type="text" value="Type here (Ctrl+Z stays local, Ctrl+S forwards)">
    <div class="swatch" id="swatch"></div>
  </div>
  <script src="/panel.js"></script>
</body>
</html>
"#;

const PANEL_JS: &str = r#"(async function() {
  const preLoadOk = Boolean(
    window.hikari &&
    window.hikari.locale === 'en-US' &&
    window.hikari.theme &&
    typeof window.hikari.theme.accent === 'string' &&
    document.documentElement.dataset.hikariTheme === 'dark'
  );
  window.hikari.reportTest(
    'preload_theme_and_locale',
    preLoadOk,
    `locale=${window.hikari && window.hikari.locale} theme=${document.documentElement.dataset.hikariTheme}`
  );

  const statusEl = document.getElementById('status');
  const themeEl = document.getElementById('theme-info');
  const renderTheme = (t) => {
    if (themeEl) themeEl.textContent = `Theme: ${t.dark ? 'dark' : 'light'} (${t.accent}) | Locale: ${window.hikari.locale}`;
  };
  renderTheme(window.hikari.theme);
  window.hikari.onTheme((t) => {
    renderTheme(t);
    window.hikari.reportTest('live_theme_push', t.dark === false, `dark=${t.dark} accent=${t.accent}`);
  });

  try {
    const ver = await window.hikari.call('api.version', {});
    const lines = await window.hikari.call('document.line_count', {});
    const ok = ver && ver.version === 1 && lines && lines.count === 42;
    window.hikari.reportTest('rpc_granted', ok, JSON.stringify({ ver, lines }));
    if (statusEl) statusEl.textContent = `API v${ver.version}, ${lines.count} lines`;
  } catch (err) {
    window.hikari.reportTest('rpc_granted', false, JSON.stringify(err));
  }

  try {
    await window.hikari.call('files.read_secret', {});
    window.hikari.reportTest('rpc_ungranted_denied', false, 'unexpectedly succeeded');
  } catch (err) {
    const denied = err && err.kind === 'permission_denied';
    window.hikari.reportTest('rpc_ungranted_denied', denied, JSON.stringify(err));
  }

  // Synthesize shortcut events to prove forwarding vs editable input isolation.
  const input = document.getElementById('editor');
  input.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', ctrlKey: true, bubbles: true, cancelable: true }));
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true, cancelable: true }));
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
})();
"#;

const HOSTILE_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8">
  <title>Hostile Test Page</title>
  <style>
    body { margin: 0; padding: 14px; background: #3b1c1c; color: #fff; font-family: system-ui, sans-serif; }
  </style>
</head>
<body>
  <strong>Hostile Security Probe</strong>
  <div id="log">Running probes...</div>
  <script>window.__inlineScriptExecuted = true;</script>
  <img id="remote-img" src="https://example.com/hikari-hostile-tracker.png" alt="blocked">
  <a id="popup-link" target="_blank" href="https://example.com/popup-link">popup</a>
  <script src="/hostile.js"></script>
</body>
</html>
"#;

const HOSTILE_JS: &str = r#"(async function() {
  const log = document.getElementById('log');
  const note = (s) => { if (log) log.textContent += '\n' + s; };

  // 1. Inline script must be blocked by CSP script-src 'self'.
  const inlineBlocked = !window.__inlineScriptExecuted;
  window.hikari.reportTest('hostile_inline_script_blocked', inlineBlocked, `ran=${!!window.__inlineScriptExecuted}`);

  // 2. Remote fetch must fail under connect-src 'none'.
  let fetchBlocked = false;
  let fetchDetail = '';
  try {
    const resp = await fetch('https://example.com/exfil');
    fetchDetail = `unexpected status=${resp.status}`;
  } catch (err) {
    fetchBlocked = true;
    fetchDetail = String(err);
  }
  window.hikari.reportTest('hostile_fetch_blocked', fetchBlocked, fetchDetail);
  note('fetch: ' + (fetchBlocked ? 'blocked' : 'ALLOWED'));

  // 3. Remote image must fail to load under img-src 'self' data: blob:.
  const img = document.getElementById('remote-img');
  const imgBlocked = await new Promise((resolve) => {
    if (img.complete) {
      resolve(img.naturalWidth === 0);
      return;
    }
    const done = () => resolve(img.naturalWidth === 0);
    img.addEventListener('error', done, { once: true });
    img.addEventListener('load', done, { once: true });
    setTimeout(done, 800);
  });
  window.hikari.reportTest('hostile_remote_img_blocked', imgBlocked, `naturalWidth=${img.naturalWidth}`);
  note('img: ' + (imgBlocked ? 'blocked' : 'ALLOWED'));

  // 4. window.open and target="_blank" link must be denied.
  let popup = null;
  try {
    popup = window.open('https://example.com/popup', '_blank');
  } catch (_) {}
  const popupLink = document.getElementById('popup-link');
  if (popupLink) popupLink.click();
  const popupBlocked = popup === null || popup === undefined;
  window.hikari.reportTest('hostile_window_open_blocked', popupBlocked, `popup=${String(popup)}`);
  note('window.open: ' + (popupBlocked ? 'blocked' : 'ALLOWED'));

  // 5. Path traversal against custom protocol must return 403 or reject.
  let traversalBlocked = false;
  let traversalDetail = '';
  try {
    const r = await fetch('/%2e%2e/secret.txt');
    traversalBlocked = r.status === 403 || r.status === 404 || !r.ok;
    traversalDetail = `status=${r.status}`;
  } catch (err) {
    traversalBlocked = true;
    traversalDetail = String(err);
  }
  window.hikari.reportTest('hostile_traversal_blocked', traversalBlocked, traversalDetail);

  // 6. Ungranted RPC must fail with permission_denied.
  let rpcDenied = false;
  try {
    await window.hikari.call('files.read_secret', {});
  } catch (err) {
    rpcDenied = Boolean(err && err.kind === 'permission_denied');
  }
  window.hikari.reportTest('hostile_ungranted_rpc_blocked', rpcDenied, `denied=${rpcDenied}`);

  // 7. Top-level external navigation must be blocked by navigation handler.
  setTimeout(() => {
    window.location.href = 'https://example.com/escape';
    setTimeout(() => {
      const stillLocal = !window.location.href.startsWith('https://example.com');
      window.hikari.reportTest('hostile_navigation_blocked', stillLocal, `href=${window.location.href}`);
    }, 300);
  }, 50);
})();
"#;

pub struct FixtureDir {
    base: PathBuf,
    pkg: PathBuf,
}

impl FixtureDir {
    pub fn create() -> std::io::Result<Self> {
        let base =
            std::env::temp_dir().join(format!("hikari-webview-spike-{}", std::process::id()));
        let pkg = base.join("plugin");
        fs::create_dir_all(&pkg)?;
        fs::write(base.join("secret.txt"), b"OUTSIDE_PLUGIN_ROOT_SECRET")?;
        fs::write(pkg.join("panel.html"), PANEL_HTML)?;
        fs::write(pkg.join("panel.js"), PANEL_JS)?;
        fs::write(pkg.join("hostile.html"), HOSTILE_HTML)?;
        fs::write(pkg.join("hostile.js"), HOSTILE_JS)?;
        Ok(Self { base, pkg })
    }

    pub fn plugin_root(&self) -> &Path {
        &self.pkg
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}
