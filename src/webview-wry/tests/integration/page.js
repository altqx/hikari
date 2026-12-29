(async () => {
  const before = [history.length, document.referrer, window.name];
  const at = (name) => `127.0.0.1:${PORTS[name]}`;
  const attempt = async (action) => {
    try {
      await action();
    } catch (_) {}
  };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

  for (const rel of ['dns-prefetch', 'preconnect', 'prefetch']) {
    const link = document.createElement('link');
    link.rel = rel;
    link.href = `http://${at('hint')}/`;
    document.head.append(link);
  }
  await attempt(() => fetch(`http://${at('request')}/`, { mode: 'no-cors' }));
  await attempt(() => new WebSocket(`ws://${at('request')}/`));
  const frame = document.createElement('iframe');
  document.body.append(frame);
  for (const scope of [window, frame.contentWindow]) {
    await attempt(async () => {
      const connection = new scope.RTCPeerConnection({
        iceServers: [
          { urls: `stun:${at('datagram')}` },
          { urls: `turn:${at('relay')}?transport=tcp`, username: 'page', credential: 'page' },
        ],
      });
      connection.createDataChannel('page');
      await connection.setLocalDescription(await connection.createOffer());
    });
  }

  const file = document.createElement('a');
  file.href = URL.createObjectURL(new Blob(['page']));
  file.download = DOWNLOAD;
  document.body.append(file);
  file.click();

  let microphone = 'granted';
  await attempt(async () => {
    const asked = navigator.mediaDevices.getUserMedia({ audio: true });
    await asked.catch(() => (microphone = 'refused'));
  });
  if (!navigator.mediaDevices) microphone = 'refused';

  const form = document.createElement('form');
  form.action = `http://${at('navigation')}/`;
  document.body.append(form);
  form.submit();
  await pause(500);
  location.href = `http://${at('navigation')}/`;
  await pause(500);
  await attempt(() => window.open(`http://${at('navigation')}/`));
  await pause(2000);

  const pressEscape = async () => {
    const options = { key: 'Escape', bubbles: true, cancelable: true };
    document.body.dispatchEvent(new KeyboardEvent('keydown', options));
    await pause(50);
  };
  window.addEventListener('keydown', (e) => e.preventDefault(), { once: true });
  await pressEscape();
  await pressEscape();

  const answer = await hikari.call('lines.count', {});
  const text = 'あ'.repeat(400_000);
  const oversized = await hikari.call('lines.edit', { text }).catch((problem) => problem.code);
  hikari.postMessage({ before, microphone, lines: answer.count, oversized });
})();
