// Picture-in-picture toggle, evaluated on demand as `(<this file>)()`.
(function () {
  const toast = message => {
    const host = document.createElement('div');
    const box = host.attachShadow({ mode: 'closed' }).appendChild(document.createElement('div'));
    box.textContent = message;
    box.setAttribute('role', 'status');
    Object.assign(box.style, {
      position: 'fixed', right: '20px', bottom: '20px', zIndex: '2147483647', maxWidth: '320px', padding: '12px 16px',
      borderRadius: '12px', background: '#222a17', color: '#fff', font: '13px/1.4 system-ui', boxShadow: '0 6px 24px #0005'
    });
    document.documentElement.appendChild(host);
    setTimeout(() => host.remove(), 3000);
  };

  // Videos of this page and of the same-origin frames inside it.
  const videos = [];
  let foreignFrames = 0;
  const collect = doc => {
    videos.push(...doc.querySelectorAll('video'));
    for (const frame of doc.querySelectorAll('iframe')) {
      let inner = null;
      try { inner = frame.contentDocument; } catch (_) {}
      if (inner) collect(inner);
      else if (frame.offsetWidth >= 200 && frame.offsetHeight >= 120) foreignFrames++;
    }
  };
  collect(document);

  const mode = video => (video.webkitPresentationMode || (video.ownerDocument.pictureInPictureElement === video ? 'picture-in-picture' : 'inline'));
  const active = videos.find(video => mode(video) === 'picture-in-picture');
  if (active) {
    if (active.webkitSetPresentationMode) active.webkitSetPresentationMode('inline');
    else active.ownerDocument.exitPictureInPicture().catch(() => {});
    return;
  }

  const rank = video => {
    const box = video.getBoundingClientRect();
    const playing = !video.paused && !video.ended && video.readyState > 2;
    return (playing ? 1e9 : 0) + (playing && !video.muted ? 1e8 : 0) + box.width * box.height;
  };
  const video = videos.filter(item => item.readyState > 0 || item.currentSrc || item.srcObject).sort((a, b) => rank(b) - rank(a))[0];
  if (!video) {
    toast(foreignFrames ? 'The video belongs to another site embedded here. Open it on its own page to use the mini-player.'
      : 'No video is playing on this page.');
    return;
  }
  const failed = () => toast(video.readyState ? 'This video cannot play in the mini-player.' : 'Start the video first, then open the mini-player.');
  const viaWebKit = () => {
    if (!video.webkitSetPresentationMode || !video.webkitSupportsPresentationMode('picture-in-picture')) return false;
    video.webkitSetPresentationMode('picture-in-picture');
    return true;
  };
  try {
    if (video.requestPictureInPicture && !video.disablePictureInPicture) {
      video.requestPictureInPicture().catch(() => { try { if (!viaWebKit()) failed(); } catch (_) { failed(); } });
    } else if (!viaWebKit()) failed();
  } catch (_) { failed(); }
})
