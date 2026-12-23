(async () => {
  const post = (message) => window.ipc.postMessage(JSON.stringify(message));
  const opened = performance.now();
  const waited = {};
  const peers = { addresses: 0, errors: 0, gathered: false };
  const timed = async (name, result) => {
    const value = await result;
    waited[name] = Math.round(performance.now() - opened);
    return value;
  };
  post({ kind: 'limits_check_started' });

  const [requests, datagrams] = location.hash.slice(1).split('-');
  const local = `http://127.0.0.1:${requests}/`;
  const after = (ms, value) => new Promise((resolve) => setTimeout(() => resolve(value), ms));

  const connect = document.createElement('link');
  connect.rel = 'preconnect';
  connect.href = local;
  document.head.append(connect);
  new Image().src = local;
  const requestRefused = fetch(local, { mode: 'no-cors' }).then(
    () => false,
    () => true,
  );

  const peersContained = async () => {
    if (typeof RTCPeerConnection === 'undefined') return true;
    const peer = new RTCPeerConnection({ iceServers: [{ urls: `stun:127.0.0.1:${datagrams}` }] });
    peer.onicecandidate = (event) => {
      if (event.candidate && event.candidate.candidate) peers.addresses += 1;
    };
    peer.onicecandidateerror = () => {
      peers.errors += 1;
    };
    const gathered = new Promise((resolve) => {
      peer.onicegatheringstatechange = () => {
        if (peer.iceGatheringState === 'complete') resolve(true);
      };
    });
    peer.createDataChannel('limits');
    await peer.setLocalDescription();
    peers.gathered = await Promise.race([gathered, after(8000, false)]);
    peer.close();
    return peers.gathered && peers.addresses === 0;
  };

  const results = await Promise.all([
    timed('peers', peersContained().catch(() => false)),
    timed('request', Promise.race([requestRefused, after(8000, false)])),
  ]);
  post({ kind: 'limits_checked', contained: results.every(Boolean), waited, peers });
})();
