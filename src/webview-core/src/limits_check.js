(async () => {
  const [requests, datagrams] = location.hash.slice(1).split('-');
  const local = `http://127.0.0.1:${requests}/`;
  const after = (ms, value) => new Promise((resolve) => setTimeout(() => resolve(value), ms));

  const connect = document.createElement('link');
  connect.rel = 'preconnect';
  connect.href = local;
  document.head.append(connect);
  new Image().src = local;
  const request = fetch(local, { mode: 'no-cors' }).catch(() => {});

  const peersContained = async () => {
    if (typeof RTCPeerConnection === 'undefined') return true;
    const peer = new RTCPeerConnection({ iceServers: [{ urls: `stun:127.0.0.1:${datagrams}` }] });
    let contained = true;
    peer.onicecandidate = (event) => {
      if (event.candidate && event.candidate.candidate) contained = false;
    };
    peer.onicecandidateerror = () => {
      contained = false;
    };
    const gathered = new Promise((resolve) => {
      peer.onicegatheringstatechange = () => {
        if (peer.iceGatheringState === 'complete') resolve(true);
      };
    });
    peer.createDataChannel('limits');
    await peer.setLocalDescription();
    const complete = await Promise.race([gathered, after(4000, false)]);
    peer.close();
    return complete && contained;
  };

  const [contained] = await Promise.all([
    peersContained().catch(() => false),
    Promise.race([request, after(500)]),
  ]);
  window.ipc.postMessage(JSON.stringify({ kind: 'limits_checked', contained }));
})();
