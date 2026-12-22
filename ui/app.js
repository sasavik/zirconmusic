const invoke = (cmd, args = {}) => window.__TAURI__.core.invoke(cmd, args);
const listen = (ev, cb) => window.__TAURI__.event.listen(ev, cb);

const PLACEHOLDER_SVG = 'data:image/svg+xml;utf8,' + encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="240" height="240" viewBox="0 0 240 240"><rect width="240" height="240" fill="#18181c"/><text x="50%" y="54%" dominant-baseline="middle" text-anchor="middle" fill="#71717a" font-family="sans-serif" font-size="56">♪</text></svg>'
);

window.onCoverError = function (img) {
  if (img && img.src !== PLACEHOLDER_SVG) {
    img.src = PLACEHOLDER_SVG;
  }
};

const EQ_FREQS_10 = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const EQ_INDICES_5 = [1, 3, 5, 7, 9];

const THEME_PRESETS = {
  opencode: { name: 'OpenCode Монохром (по умолчанию)', bgMain: '#09090b', bgPanel: '#111114', bgElev: '#18181c', border: '#27272a', accent: '#ffffff' },
  amoled: { name: 'AMOLED Чёрный', bgMain: '#000000', bgPanel: '#08080a', bgElev: '#111115', border: '#202026', accent: '#e4e4e7' },
  graphite: { name: 'Графитовый стальной', bgMain: '#111317', bgPanel: '#181b20', bgElev: '#20242b', border: '#2e333d', accent: '#38bdf8' },
  crimson: { name: 'Багровый акцент', bgMain: '#0d090b', bgPanel: '#150e12', bgElev: '#1f141a', border: '#36202b', accent: '#f43f5e' },
  emerald: { name: 'Изумрудный', bgMain: '#080d0b', bgPanel: '#0e1714', bgElev: '#15221d', border: '#223830', accent: '#10b981' }
};

const state = {
  view: 'home',
  settingsTab: 'general',
  visMode: 'cover',
  queue: [],
  currentIndex: -1,
  currentTrack: null,
  shuffle: false,
  repeat: false,
  miniMode: false,

  likedTracks: [],
  likedSet: new Set(),
  offlineTracks: [],
  offlineSet: new Set(),
  historyTracks: [],
  localTracks: [],
  favoriteArtists: [],
  favoriteAlbums: [],
  playlists: [],

  searchQuery: '',
  searchTracks: [],
  searchArtists: [],
  flowItems: [],
  flowActive: false,
  flowMode: 'personal',
  flowSeed: null,

  artistPage: null,
  albumView: null,
  playlistViewId: null,

  lyricsPlain: null,
  lyricsSynced: [],
  lyricsTranslation: '',

  profile: { nickname: 'Слушатель Zircon', bio: 'Музыка без лишнего шума', avatar_url: '' },
  tokens: { spotify_token: '', custom_proxy: '' },
  networkStatus: 'Проверка...',
  cacheInfo: { total_bytes: 0, track_count: 0, limit_mb: 2048 },

  soundMode: 'normal',
  eqMode: localStorage.getItem('zm_eq_mode') || 'basic',
  eqGains: JSON.parse(localStorage.getItem('zm_eq_gains') || '[0,0,0,0,0,0,0,0,0,0]'),
  masterGainDb: parseFloat(localStorage.getItem('zm_master_db') || '0'),
  discordEnabled: localStorage.getItem('zm_discord') !== 'false',
  dynamicAccent: localStorage.getItem('zm_dyn_accent') === 'true',
  themeKey: localStorage.getItem('zm_theme_key') || 'opencode',
  customColors: JSON.parse(localStorage.getItem('zm_custom_colors') || 'null'),
  wallpaperUrl: localStorage.getItem('zm_wallpaper') || '',
  wallpaperDim: parseFloat(localStorage.getItem('zm_wallpaper_dim') || '0.72'),

  sleepTimerId: null,
  preloadingUid: null,
  listenReportedForUid: null,
  listenedSeconds: 0,
  lastTickTime: 0
};

const audio = document.getElementById('audioEngine');
let audioCtx = null;
let mediaSource = null;
let preampNode = null;
let eqFilterNodes = [];
let dryGainNode = null;
let wetGainNode = null;
let convolverNode = null;
let analyserNode = null;
let visAnimId = null;

function trackUid(t) {
  return `${t.source}:${t.id}`;
}

function formatTime(sec) {
  if (!sec || isNaN(sec) || sec < 0) return '0:00';
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${s < 10 ? '0' : ''}${s}`;
}

function escapeHtml(str) {
  return String(str || '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function toPlayableSrc(rawUrl) {
  if (!rawUrl) return '';
  if (/^(https?:|data:|asset:)/i.test(rawUrl)) return rawUrl;

  let filePath = String(rawUrl).trim();
  if (/^file:\/\//i.test(filePath)) {
    try {
      filePath = decodeURIComponent(filePath.replace(/^file:\/\//i, ''));
    } catch (_) {
      filePath = filePath.replace(/^file:\/\//i, '');
    }
  }
  filePath = filePath.replace(/\\/g, '/');

  if (window.__TAURI__?.core?.convertFileSrc) {
    return window.__TAURI__.core.convertFileSrc(filePath);
  }
  return rawUrl;
}

/* ==================== ТЕМЫ, ОБОИ И ДИНАМИЧЕСКИЙ АКЦЕНТ ==================== */

function getContrastFg(hex) {
  const c = String(hex || '').replace('#', '');
  if (c.length < 6) return '#09090b';
  const r = parseInt(c.slice(0, 2), 16);
  const g = parseInt(c.slice(2, 4), 16);
  const b = parseInt(c.slice(4, 6), 16);
  const yiq = (r * 299 + g * 587 + b * 114) / 1000;
  return yiq >= 145 ? '#09090b' : '#ffffff';
}

function applyThemeColors(colors) {
  const r = document.documentElement.style;
  if (colors.bgMain) r.setProperty('--bg-main', colors.bgMain);
  if (colors.bgPanel) r.setProperty('--bg-panel', colors.bgPanel);
  if (colors.bgElev) r.setProperty('--bg-elevated', colors.bgElev);
  if (colors.border) r.setProperty('--border', colors.border);
  if (colors.accent) {
    r.setProperty('--accent', colors.accent);
    r.setProperty('--accent-fg', getContrastFg(colors.accent));
  }
}

function applySavedTheme() {
  if (state.themeKey === 'custom' && state.customColors) {
    applyThemeColors(state.customColors);
  } else {
    const preset = THEME_PRESETS[state.themeKey] || THEME_PRESETS.opencode;
    applyThemeColors(preset);
  }
}

function applyWallpaper() {
  const wp = document.getElementById('customWallpaper');
  const dim = document.getElementById('customWallpaperDim');
  if (state.wallpaperUrl && state.wallpaperUrl.trim()) {
    wp.style.backgroundImage = `url("${state.wallpaperUrl.trim()}")`;
    dim.style.background = `rgba(9, 9, 11, ${state.wallpaperDim})`;
    document.body.classList.add('has-wallpaper');
  } else {
    wp.style.backgroundImage = 'none';
    document.body.classList.remove('has-wallpaper');
  }
}

function extractCoverAccent(coverUrl) {
  if (!state.dynamicAccent) return;
  if (!coverUrl || coverUrl.startsWith('data:image/svg')) {
    applySavedTheme();
    return;
  }
  const img = new Image();
  img.crossOrigin = 'anonymous';
  img.onload = () => {
    try {
      const canvas = document.createElement('canvas');
      canvas.width = 24;
      canvas.height = 24;
      const ctx = canvas.getContext('2d');
      ctx.drawImage(img, 0, 0, 24, 24);
      const data = ctx.getImageData(0, 0, 24, 24).data;
      let bestR = 255, bestG = 255, bestB = 255, bestScore = -1;
      for (let i = 0; i < data.length; i += 4) {
        const r = data[i], g = data[i + 1], b = data[i + 2];
        const max = Math.max(r, g, b), min = Math.min(r, g, b);
        const sat = max === 0 ? 0 : (max - min) / max;
        const luma = (r + g + b) / 3;
        if (luma > 45 && luma < 235) {
          const score = sat * 100 + luma * 0.25;
          if (score > bestScore) {
            bestScore = score;
            bestR = r; bestG = g; bestB = b;
          }
        }
      }
      const hex = '#' + [bestR, bestG, bestB].map(v => v.toString(16).padStart(2, '0')).join('');
      applyThemeColors({ accent: hex });
    } catch (_) {
      applySavedTheme();
    }
  };
  img.onerror = () => applySavedTheme();
  img.src = coverUrl;
}

/* ==================== WEB AUDIO API (EQ, REVERB, ВИЗУАЛИЗАТОРЫ) ==================== */

function initWebAudio() {
  if (audioCtx) {
    if (audioCtx.state === 'suspended') audioCtx.resume().catch(() => {});
    return;
  }
  const Ctx = window.AudioContext || window.webkitAudioContext;
  if (!Ctx) return;

  audioCtx = new Ctx();
  mediaSource = audioCtx.createMediaElementSource(audio);
  preampNode = audioCtx.createGain();

  eqFilterNodes = EQ_FREQS_10.map((freq, idx) => {
    const filter = audioCtx.createBiquadFilter();
    filter.type = idx === 0 ? 'lowshelf' : idx === EQ_FREQS_10.length - 1 ? 'highshelf' : 'peaking';
    filter.frequency.value = freq;
    filter.Q.value = 1.1;
    filter.gain.value = state.eqGains[idx] || 0;
    return filter;
  });

  convolverNode = audioCtx.createConvolver();
  convolverNode.buffer = buildReverbImpulse(audioCtx, 2.2, 2.5);
  dryGainNode = audioCtx.createGain();
  wetGainNode = audioCtx.createGain();
  dryGainNode.gain.value = 1.0;
  wetGainNode.gain.value = 0.0;

  analyserNode = audioCtx.createAnalyser();
  analyserNode.fftSize = 256;

  mediaSource.connect(preampNode);
  let prev = preampNode;
  for (const f of eqFilterNodes) {
    prev.connect(f);
    prev = f;
  }
  prev.connect(dryGainNode);
  prev.connect(convolverNode);
  convolverNode.connect(wetGainNode);

  dryGainNode.connect(analyserNode);
  wetGainNode.connect(analyserNode);
  analyserNode.connect(audioCtx.destination);

  applyMasterAndEq();
  applySoundMode(state.soundMode);
}

function buildReverbImpulse(ctx, duration, decay) {
  const rate = ctx.sampleRate;
  const len = Math.floor(rate * duration);
  const impulse = ctx.createBuffer(2, len, rate);
  for (let ch = 0; ch < 2; ch++) {
    const data = impulse.getChannelData(ch);
    for (let i = 0; i < len; i++) {
      data[i] = (Math.random() * 2 - 1) * Math.pow(1 - i / len, decay);
    }
  }
  return impulse;
}

function applyMasterAndEq() {
  if (preampNode) {
    preampNode.gain.value = Math.pow(10, state.masterGainDb / 20);
  }
  eqFilterNodes.forEach((f, idx) => {
    f.gain.value = state.eqGains[idx] || 0;
  });
  localStorage.setItem('zm_eq_gains', JSON.stringify(state.eqGains));
  localStorage.setItem('zm_master_db', String(state.masterGainDb));
  localStorage.setItem('zm_eq_mode', state.eqMode);
}

function applySoundMode(mode) {
  state.soundMode = mode;
  const btn = document.getElementById('btnSoundMode');
  if (mode === 'slowed') {
    audio.preservesPitch = false;
    audio.playbackRate = 0.85;
    if (dryGainNode && wetGainNode) {
      dryGainNode.gain.value = 0.78;
      wetGainNode.gain.value = 0.42;
    }
    if (btn) { btn.textContent = 'Slowed+Rev'; btn.classList.add('active'); }
  } else if (mode === 'nightcore') {
    audio.preservesPitch = false;
    audio.playbackRate = 1.24;
    if (dryGainNode && wetGainNode) {
      dryGainNode.gain.value = 1.0;
      wetGainNode.gain.value = 0.0;
    }
    if (btn) { btn.textContent = 'Nightcore'; btn.classList.add('active'); }
  } else {
    audio.preservesPitch = true;
    audio.playbackRate = 1.0;
    if (dryGainNode && wetGainNode) {
      dryGainNode.gain.value = 1.0;
      wetGainNode.gain.value = 0.0;
    }
    if (btn) { btn.textContent = 'Normal'; btn.classList.remove('active'); }
  }
}

function startVisualizersLoop() {
  if (visAnimId) cancelAnimationFrame(visAnimId);
  const timeData = new Uint8Array(128);
  const freqData = new Uint8Array(128);

  const renderLoop = () => {
    visAnimId = requestAnimationFrame(renderLoop);
    const accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#ffffff';

    const flowCanvas = document.getElementById('flowOscCanvas');
    if (flowCanvas) {
      const ctx = flowCanvas.getContext('2d');
      const w = flowCanvas.width;
      const h = flowCanvas.height;
      ctx.clearRect(0, 0, w, h);
      if (state.flowActive && !audio.paused) {
        ctx.lineWidth = 2;
        ctx.strokeStyle = accent;
        ctx.beginPath();
        if (analyserNode) {
          analyserNode.getByteTimeDomainData(timeData);
          const slice = w / timeData.length;
          let x = 0;
          for (let i = 0; i < timeData.length; i++) {
            const y = ((timeData[i] / 128.0) * h) / 2;
            if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
            x += slice;
          }
        }
        ctx.stroke();
      }
    }

    const rightCanvas = document.getElementById('rightVisCanvas');
    if (rightCanvas && state.visMode !== 'cover') {
      const ctx = rightCanvas.getContext('2d');
      const w = rightCanvas.width;
      const h = rightCanvas.height;
      ctx.clearRect(0, 0, w, h);

      if (state.visMode === 'spectrum') {
        if (analyserNode) analyserNode.getByteFrequencyData(freqData);
        const bars = 36;
        const barW = Math.floor(w / bars) - 2;
        ctx.fillStyle = accent;
        for (let i = 0; i < bars; i++) {
          const val = audio.paused ? 8 : (freqData[i * 2] || 10);
          const bh = Math.max(4, (val / 255) * (h - 24));
          ctx.fillRect(i * (barW + 2) + 4, h - bh - 8, barW, bh);
        }
      } else if (state.visMode === 'wave') {
        if (analyserNode) analyserNode.getByteTimeDomainData(timeData);
        ctx.lineWidth = 2;
        ctx.strokeStyle = accent;
        ctx.beginPath();
        const slice = w / timeData.length;
        let x = 0;
        for (let i = 0; i < timeData.length; i++) {
          const v = audio.paused ? 1.0 : (timeData[i] / 128.0);
          const y = (v * h) / 2;
          if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
          x += slice;
        }
        ctx.stroke();
      }
    }
  };
  renderLoop();
}

/* ==================== ВОСПРОИЗВЕДЕНИЕ И ПРЕДЗАГРУЗКА ==================== */

async function playQueue(tracks, startIndex = 0) {
  if (!tracks || !tracks.length) return;
  state.queue = tracks.map(t => ({ ...t }));
  updateBadges();
  await playAtIndex(startIndex);
}

async function playAtIndex(index) {
  if (index < 0 || index >= state.queue.length) return;
  state.currentIndex = index;
  const track = state.queue[index];
  state.currentTrack = track;
  state.listenReportedForUid = null;
  state.listenedSeconds = 0;
  state.lastTickTime = performance.now();

  updateNowPlayingUI();
  extractCoverAccent(track.cover_url);
  loadLyricsForTrack(track);

  try {
    const rawStream = track._preloadedUrl || track.stream_url || await invoke('resolve_stream_url', { track });
    track._preloadedUrl = rawStream;
    const playable = toPlayableSrc(rawStream);

    audio.pause();
    audio.removeAttribute('crossorigin');
    audio.muted = false;
    if (!audio.volume) audio.volume = 0.85;
    audio.src = playable;
    audio.load();
    if (track.source === 'local') initWebAudio();
    applySoundMode(state.soundMode);
    await audio.play();
    document.getElementById('btnPlayPause').textContent = '⏸';
    syncDiscordRpc(true);
  } catch (err) {
    try {
      audio.removeAttribute('crossorigin');
      audio.muted = false;
      if (!audio.volume) audio.volume = 0.85;
      audio.load();
      await audio.play();
      document.getElementById('btnPlayPause').textContent = '⏸';
    } catch (e2) {
      console.error('Ошибка воспроизведения:', e2);
    }
  }
  renderCurrentView();
}

async function preloadNextTrackIfNeeded() {
  const nextIdx = getNextQueueIndex();
  if (nextIdx < 0) return;
  const nextTr = state.queue[nextIdx];
  const uid = trackUid(nextTr);
  if (nextTr._preloadedUrl || nextTr.stream_url || state.preloadingUid === uid) return;

  state.preloadingUid = uid;
  try {
    nextTr._preloadedUrl = await invoke('resolve_stream_url', { track: nextTr });
  } catch (_) {
  } finally {
    state.preloadingUid = null;
  }
}

function getNextQueueIndex() {
  if (!state.queue.length) return -1;
  if (state.repeat) return state.currentIndex;
  if (state.shuffle && state.queue.length > 1) {
    let r = state.currentIndex;
    while (r === state.currentIndex) r = Math.floor(Math.random() * state.queue.length);
    return r;
  }
  if (state.currentIndex + 1 < state.queue.length) return state.currentIndex + 1;
  if (state.flowActive) return -2;
  return -1;
}

async function playNext() {
  const nextIdx = getNextQueueIndex();
  if (nextIdx === -2) {
    await triggerZirconFlow(state.flowMode, state.flowSeed, false);
    return;
  }
  if (nextIdx >= 0) await playAtIndex(nextIdx);
}

function playPrev() {
  if (audio.currentTime > 4) {
    audio.currentTime = 0;
    return;
  }
  if (state.currentIndex > 0) playAtIndex(state.currentIndex - 1);
}

audio.addEventListener('timeupdate', () => {
  const cur = audio.currentTime || 0;
  const dur = audio.duration || state.currentTrack?.duration_sec || 0;
  document.getElementById('timeCurrent').textContent = formatTime(cur);
  document.getElementById('timeTotal').textContent = formatTime(dur);
  if (dur > 0) document.getElementById('seekBar').value = (cur / dur) * 100;

  if (!audio.paused && state.currentTrack) {
    const now = performance.now();
    const dt = (now - state.lastTickTime) / 1000;
    state.lastTickTime = now;
    if (dt > 0 && dt < 2.5) state.listenedSeconds += dt;

    const uid = trackUid(state.currentTrack);
    const threshold = dur > 0 ? Math.min(dur * 0.4, 45) : 45;
    if (state.listenedSeconds >= threshold && state.listenReportedForUid !== uid) {
      state.listenReportedForUid = uid;
      invoke('record_track_listen', {
        track: state.currentTrack,
        listenedSec: Math.round(state.listenedSeconds)
      }).catch(() => {});
    }

    if (dur - cur <= 18 && dur - cur > 1) {
      preloadNextTrackIfNeeded();
    }
  }

  highlightSyncedLyric(cur);
});

audio.addEventListener('ended', () => playNext());

function syncDiscordRpc(isPlaying) {
  if (!state.discordEnabled || !state.currentTrack) return;
  const dur = Math.floor(audio.duration || state.currentTrack.duration_sec || 0);
  const rem = Math.max(0, dur - Math.floor(audio.currentTime || 0));
  invoke('update_discord_rpc', {
    title: state.currentTrack.title,
    artist: state.currentTrack.artist,
    coverUrl: state.currentTrack.cover_url || '',
    isPlaying,
    remainingSec: rem
  }).catch(() => {});
}

/* ==================== ZIRCONFLOW (КВАДРАТНАЯ ЧЁРНАЯ ДЫРА + ОСЦИЛЛОГРАФ) ==================== */

function spawnSquareVortexParticles() {
  const stage = document.getElementById('flowSquareStage');
  const btn = document.getElementById('flowSquareBtn');
  if (!stage || !btn) return;

  btn.classList.add('absorbing');
  setTimeout(() => btn.classList.remove('absorbing'), 800);

  const covers = [
    ...state.favoriteArtists.map(a => a.avatar_url),
    ...state.likedTracks.map(t => t.cover_url)
  ].filter(u => u && u.startsWith('http'));

  const count = 8;
  for (let i = 0; i < count; i++) {
    const img = document.createElement('img');
    img.className = 'vortex-particle';
    img.referrerPolicy = 'no-referrer';
    img.src = covers.length ? covers[i % covers.length] : PLACEHOLDER_SVG;
    img.onerror = () => { img.src = PLACEHOLDER_SVG; };
    img.style.setProperty('--ang', `${(360 / count) * i}deg`);
    stage.appendChild(img);
    setTimeout(() => img.remove(), 850);
  }
}

async function triggerZirconFlow(mode = 'personal', seed = null, withAnim = true) {
  state.flowMode = mode;
  state.flowSeed = seed;
  state.flowActive = true;
  document.getElementById('btnFlowPill').classList.add('active');

  if (withAnim) spawnSquareVortexParticles();

  const excludeIds = state.flowItems.map(f => f.track.id).slice(-30);
  try {
    const items = await invoke('generate_zirconflow', {
      mode,
      seedTrack: mode === 'track' ? seed : null,
      artistName: mode === 'artist' ? seed : null,
      excludeIds
    });
    state.flowItems = items;
    updateBadges();
    if (state.view === 'home' || state.view === 'flow') renderCurrentView();
    if (items.length) {
      await playQueue(items.map(i => i.track), 0);
    }
  } catch (e) {
    console.error('Ошибка ZirconFlow:', e);
  }
}

/* ==================== ОБНОВЛЕНИЕ ПАНЕЛЕЙ И ОБЛОЖЕК ==================== */

function updateNowPlayingUI() {
  const t = state.currentTrack;
  const coverSrc = (t && t.cover_url && t.cover_url.trim()) ? t.cover_url : PLACEHOLDER_SVG;

  const pCover = document.getElementById('playerCover');
  const rCover = document.getElementById('rightBigCover');
  pCover.src = coverSrc;
  rCover.src = coverSrc;

  document.getElementById('playerTitle').textContent = t ? t.title : 'Трек не выбран';
  document.getElementById('playerArtist').textContent = t ? t.artist : 'ZirconMusic';
  document.getElementById('rightTrackTitle').textContent = t ? t.title : 'Трек не выбран';
  document.getElementById('rightTrackArtist').textContent = t ? t.artist : 'ZirconMusic 0.4.0';

  const isLiked = t && state.likedSet.has(trackUid(t));
  const rLikeBtn = document.getElementById('btnRightLike');
  rLikeBtn.textContent = isLiked ? '♥' : '♡';
  rLikeBtn.classList.toggle('liked', !!isLiked);

  const isOff = t && state.offlineSet.has(trackUid(t));
  document.getElementById('btnRightDownload').textContent = isOff ? '✓' : '↓';
}

function switchRightVisMode(mode) {
  state.visMode = mode;
  document.querySelectorAll('.vis-tab').forEach(b => {
    b.classList.toggle('active', b.dataset.vmode === mode);
  });
  const img = document.getElementById('rightBigCover');
  const cvs = document.getElementById('rightVisCanvas');
  if (mode === 'cover') {
    img.style.display = 'block';
    cvs.style.display = 'none';
  } else {
    img.style.display = 'none';
    cvs.style.display = 'block';
  }
}

function updateBadges() {
  document.getElementById('badgeFlow').textContent = state.flowItems.length;
  document.getElementById('badgeQueue').textContent = state.queue.length;
  document.getElementById('badgeArtists').textContent = state.favoriteArtists.length;
  document.getElementById('badgePlaylists').textContent = state.playlists.length;
  document.getElementById('badgeLiked').textContent = state.likedTracks.length;
  document.getElementById('badgeLocal').textContent = state.localTracks.length;
  document.getElementById('badgeOffline').textContent = state.offlineTracks.length;
  document.getElementById('navProfileName').textContent = state.profile.nickname || 'Профиль';
}

/* ==================== РЕНДЕР ВСЕХ РАЗДЕЛОВ ==================== */

function renderTrackListHtml(tracks, opts = {}) {
  if (!tracks || !tracks.length) {
    return `<div style="color:var(--text-muted);font-size:13px;padding:12px 0;">Список пока пуст.</div>`;
  }
  return `<div class="track-list">` + tracks.map((t, idx) => {
    const uid = trackUid(t);
    const isPlaying = state.currentTrack && trackUid(state.currentTrack) === uid;
    const isLiked = state.likedSet.has(uid);
    const isOff = state.offlineSet.has(uid);
    const isUnknownArtist = !t.artist || t.artist === 'Неизвестный исполнитель';
    const srcTag = t.source === 'spotify' ? 'SP' : t.source === 'local' ? 'LOC' : 'YT';
    const cov = (t.cover_url && t.cover_url.trim()) ? t.cover_url : PLACEHOLDER_SVG;

    return `
      <div class="track-row ${isPlaying ? 'playing' : ''}" data-idx="${idx}" ${opts.draggable ? 'draggable="true"' : ''}>
        ${opts.draggable ? '<span class="drag-handle" title="Перетащить">⋮⋮</span>' : ''}
        <img class="track-cover" src="${escapeHtml(cov)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" data-action="play" data-idx="${idx}" />
        <div class="track-info">
          <div class="track-title" data-action="play" data-idx="${idx}">${escapeHtml(t.title)}</div>
          <div class="track-sub">
            <span class="src-badge">${srcTag}</span>
            ${isUnknownArtist
              ? `<span class="artist-static">${escapeHtml(t.artist || 'Неизвестный исполнитель')}</span>`
              : `<span class="artist-link" data-action="open-artist" data-artist="${escapeHtml(t.artist)}" data-hint="${escapeHtml(t.title)}">${escapeHtml(t.artist)}</span>`
            }
          </div>
        </div>
        <span class="track-dur">${formatTime(t.duration_sec)}</span>
        <div class="track-actions">
          <button class="t-act-btn" data-action="flow-track" data-idx="${idx}" title="Похожие треки">≈</button>
          ${t.source !== 'local' ? `<button class="t-act-btn" data-action="offline" data-idx="${idx}" title="${isOff ? 'Удалить из кэша' : 'Скачать офлайн'}">${isOff ? '✓' : '↓'}</button>` : ''}
          <button class="t-act-btn ${isLiked ? 'liked' : ''}" data-action="like" data-idx="${idx}" title="Нравится">${isLiked ? '♥' : '♡'}</button>
          <button class="t-act-btn" data-action="add-pl" data-idx="${idx}" title="В плейлист">+</button>
          ${opts.playlistId ? `<button class="t-act-btn" data-action="rm-pl" data-idx="${idx}" title="Убрать">✕</button>` : ''}
        </div>
      </div>
    `;
  }).join('') + `</div>`;
}

function renderCurrentView() {
  const vc = document.getElementById('viewContainer');
  const bc = document.getElementById('topbarBreadcrumb');
  document.querySelectorAll('.nav-item[data-view]').forEach(el => {
    el.classList.toggle('active', el.dataset.view === state.view);
  });

  if (state.view === 'home') {
    bc.textContent = 'ГЛАВНАЯ • ZIRCONMUSIC';
    const previewLiked = state.likedTracks.slice(0, 6);
    vc.innerHTML = `
      <div class="flow-banner-box">
        <div class="flow-banner-text">
          <div class="flow-banner-title">Персональный поток ZirconFlow</div>
          <div class="flow-banner-desc">Бесконечная подборка на основе ваших лайков, любимых артистов и истории прослушиваний.</div>
        </div>
        <div class="flow-square-stage" id="flowSquareStage">
          <button class="flow-square-btn ${state.flowActive ? 'active-wave' : ''}" id="flowSquareBtn">
            <canvas class="flow-osc-canvas" id="flowOscCanvas" width="184" height="54"></canvas>
            <div class="flow-btn-caption">
              <div>${state.flowActive ? 'Поток активен' : 'Запустить'}</div>
              <div style="font-size:11px;opacity:0.8;">${state.flowActive ? 'Обновить волну' : 'ZirconFlow'}</div>
            </div>
          </button>
        </div>
      </div>

      <div class="section-header">
        <span class="section-title">Избранные артисты</span>
        <button class="btn" id="btnHomeAllArtists">Все (${state.favoriteArtists.length})</button>
      </div>
      <div class="cards-grid-3">
        ${state.favoriteArtists.slice(0, 6).map((a, i) => `
          <div class="media-card" data-home-art="${i}">
            <img src="${escapeHtml(a.avatar_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
            <div class="media-card-title">${escapeHtml(a.name)}</div>
            <div class="media-card-sub">Исполнитель</div>
          </div>
        `).join('') || '<div style="color:var(--text-muted);font-size:12px;">Добавьте любимых артистов в поиске.</div>'}
      </div>

      <div class="section-header">
        <span class="section-title">Любимые треки</span>
        <button class="btn" id="btnHomeAllLiked">Все (${state.likedTracks.length})</button>
      </div>
      ${renderTrackListHtml(previewLiked)}

      <div class="section-header">
        <span class="section-title">Подборки и плейлисты</span>
        <button class="btn" id="btnHomeAllPlaylists">Все (${state.playlists.length})</button>
      </div>
      <div class="cards-grid-3">
        <div class="media-card" id="cardQuickMixIndie">
          <img src="${escapeHtml(state.likedTracks[0]?.cover_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
          <div class="media-card-title">Микс дня • ZirconFlow</div>
          <div class="media-card-sub">Автоподборка по вкусу</div>
        </div>
        ${state.playlists.slice(0, 5).map(p => `
          <div class="media-card" data-home-pl="${p.id}">
            <img src="${escapeHtml(p.cover_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
            <div class="media-card-title">${escapeHtml(p.name)}</div>
            <div class="media-card-sub">${p.tracks.length} треков</div>
          </div>
        `).join('')}
      </div>
    `;

    document.getElementById('flowSquareBtn').onclick = () => triggerZirconFlow('personal', null, true);
    document.getElementById('btnHomeAllArtists').onclick = () => { state.view = 'artists'; renderCurrentView(); };
    document.getElementById('btnHomeAllLiked').onclick = () => { state.view = 'liked'; renderCurrentView(); };
    document.getElementById('btnHomeAllPlaylists').onclick = () => { state.view = 'playlists'; renderCurrentView(); };
    document.getElementById('cardQuickMixIndie').onclick = () => triggerZirconFlow('personal', null, true);

    vc.querySelectorAll('[data-home-art]').forEach(el => {
      el.onclick = () => openArtistPage(state.favoriteArtists[Number(el.dataset.homeArt)].name, null, null);
    });
    vc.querySelectorAll('[data-home-pl]').forEach(el => {
      el.onclick = () => {
        state.playlistViewId = Number(el.dataset.homePl);
        state.view = 'playlist';
        renderCurrentView();
      };
    });
    bindTrackListEvents(vc, previewLiked);
    return;
  }

  if (state.view === 'search') {
    bc.textContent = 'ПОИСК • YOUTUBE MUSIC + SPOTIFY';
    vc.innerHTML = `
      <div class="search-bar-inline">
        <input type="text" id="searchPageInput" value="${escapeHtml(state.searchQuery)}" placeholder="Введите название трека, артиста или ссылку Spotify..." />
        <button class="btn btn-accent" id="btnDoSearch">Найти</button>
      </div>

      ${state.searchArtists.length ? `
        <div class="section-title" style="margin-bottom:8px;">Исполнители и группы</div>
        <div class="cards-grid-3">
          ${state.searchArtists.map((a, i) => `
            <div class="media-card" data-s-art="${i}">
              <img src="${escapeHtml(a.avatar_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
              <div class="media-card-title">${escapeHtml(a.name)}</div>
              <div style="display:flex;justify-content:space-between;align-items:center;">
                <span class="media-card-sub">${escapeHtml(a.genre)}</span>
                <button class="pill-btn" data-s-fav="${i}">${a.is_favorite ? '★' : '+'}</button>
              </div>
            </div>
          `).join('')}
        </div>
      ` : ''}

      <div class="section-title" style="margin-bottom:8px;">Треки</div>
      ${renderTrackListHtml(state.searchTracks)}
    `;

    const inp = document.getElementById('searchPageInput');
    inp.focus();
    inp.onkeydown = (e) => { if (e.key === 'Enter') performSearch(inp.value); };
    document.getElementById('btnDoSearch').onclick = () => performSearch(inp.value);

    vc.querySelectorAll('[data-s-art]').forEach(el => {
      el.onclick = (e) => {
        if (e.target.dataset.sFav !== undefined) return;
        const art = state.searchArtists[Number(el.dataset.sArt)];
        openArtistPage(art.name, art.id, null);
      };
    });
    vc.querySelectorAll('[data-s-fav]').forEach(btn => {
      btn.onclick = async (e) => {
        e.stopPropagation();
        const art = state.searchArtists[Number(btn.dataset.sFav)];
        art.is_favorite = await invoke('toggle_favorite_artist', { name: art.name, avatarUrl: art.avatar_url });
        await refreshLibraryData();
        renderCurrentView();
      };
    });
    bindTrackListEvents(vc, state.searchTracks);
    return;
  }

  if (state.view === 'flow') {
    bc.textContent = `ZIRCONFLOW • ${state.flowItems.length} ТРЕКОВ`;
    const flowTracks = state.flowItems.map(f => f.track);
    vc.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
        <h2 style="font-size:18px;">Поток ZirconFlow (${flowTracks.length})</h2>
        <button class="btn btn-accent" id="btnFlowReload">↻ Обновить волну</button>
      </div>
      ${renderTrackListHtml(flowTracks)}
    `;
    document.getElementById('btnFlowReload').onclick = () => triggerZirconFlow(state.flowMode, state.flowSeed, false);
    bindTrackListEvents(vc, flowTracks);
    return;
  }

  if (state.view === 'queue') {
    bc.textContent = `ОЧЕРЕДЬ ВОСПРОИЗВЕДЕНИЯ • ${state.queue.length}`;
    vc.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
        <h2 style="font-size:18px;">Текущая очередь (перетаскивайте треки)</h2>
      </div>
      ${renderTrackListHtml(state.queue, { draggable: true })}
    `;
    bindTrackListEvents(vc, state.queue, {
      onReorder: (newOrder) => {
        const curUid = state.currentTrack ? trackUid(state.currentTrack) : null;
        state.queue = newOrder;
        if (curUid) state.currentIndex = state.queue.findIndex(x => trackUid(x) === curUid);
        renderCurrentView();
      }
    });
    return;
  }

  if (state.view === 'artists') {
    bc.textContent = `ИЗБРАННЫЕ АРТИСТЫ • ${state.favoriteArtists.length}`;
    vc.innerHTML = `
      <h2 style="font-size:18px;margin-bottom:14px;">Избранные артисты (${state.favoriteArtists.length})</h2>
      <div class="cards-grid-3">
        ${state.favoriteArtists.map((a, i) => `
          <div class="media-card" data-f-art="${i}">
            <img src="${escapeHtml(a.avatar_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
            <div class="media-card-title">${escapeHtml(a.name)}</div>
            <div class="media-card-sub">Исполнитель</div>
          </div>
        `).join('') || '<div style="color:var(--text-muted);font-size:13px;">Нет избранных артистов.</div>'}
      </div>
    `;
    vc.querySelectorAll('[data-f-art]').forEach(el => {
      el.onclick = () => openArtistPage(state.favoriteArtists[Number(el.dataset.fArt)].name, null, null);
    });
    return;
  }

  if (state.view === 'playlists') {
    bc.textContent = `ПЛЕЙЛИСТЫ • ${state.playlists.length}`;
    vc.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
        <h2 style="font-size:18px;">Мои плейлисты (${state.playlists.length})</h2>
        <div style="display:flex;gap:8px;">
          <button class="btn btn-accent" id="btnCreatePl">+ Создать плейлист</button>
          <button class="btn" id="btnImportPl">↓ Импорт YT / Spotify</button>
        </div>
      </div>
      <div class="cards-grid-3">
        ${state.playlists.map(p => `
          <div class="media-card" data-pl-card="${p.id}">
            <img src="${escapeHtml(p.cover_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
            <div class="media-card-title">${escapeHtml(p.name)}</div>
            <div class="media-card-sub">${p.tracks.length} треков</div>
          </div>
        `).join('') || '<div style="color:var(--text-muted);font-size:13px;">Плейлистов пока нет.</div>'}
      </div>
    `;

    document.getElementById('btnCreatePl').onclick = async () => {
      const name = prompt('Название нового плейлиста:');
      if (name && name.trim()) {
        const id = await invoke('create_playlist', { name: name.trim(), coverUrl: '' });
        await refreshLibraryData();
        state.playlistViewId = id;
        state.view = 'playlist';
        renderCurrentView();
      }
    };
    document.getElementById('btnImportPl').onclick = async () => {
      const url = prompt('Ссылка на публичный плейлист YouTube Music или Spotify:');
      if (url && url.trim()) {
        try {
          const pl = await invoke('import_external_playlist', { url: url.trim(), customName: null });
          await refreshLibraryData();
          state.playlistViewId = pl.id;
          state.view = 'playlist';
          renderCurrentView();
        } catch (e) {
          alert(e);
        }
      }
    };
    vc.querySelectorAll('[data-pl-card]').forEach(el => {
      el.onclick = () => {
        state.playlistViewId = Number(el.dataset.plCard);
        state.view = 'playlist';
        renderCurrentView();
      };
    });
    return;
  }

  if (state.view === 'playlist') {
    const pl = state.playlists.find(p => p.id === state.playlistViewId);
    if (!pl) { state.view = 'playlists'; renderCurrentView(); return; }
    bc.textContent = `ПЛЕЙЛИСТ • ${pl.name.toUpperCase()}`;

    vc.innerHTML = `
      <div class="page-top-nav">
        <button class="btn" id="btnBackPlaylist">← Назад</button>
        <span>ПЛЕЙЛИСТ • ${escapeHtml(pl.name)}</span>
      </div>
      <div class="hero-banner">
        <img class="hero-cover" src="${escapeHtml(pl.cover_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
        <div class="hero-meta">
          <div style="font-size:11px;color:var(--text-muted);">ПЛЕЙЛИСТ • ${pl.tracks.length} ТРЕКОВ</div>
          <div class="hero-title">${escapeHtml(pl.name)}</div>
          <div style="display:flex;gap:8px;flex-wrap:wrap;">
            <button class="btn btn-accent" id="btnPlayPl">▶ Слушать всё</button>
            <button class="btn" id="btnEditPl">Изменить</button>
            <button class="btn btn-danger" id="btnDelPl">Удалить</button>
          </div>
        </div>
      </div>
      ${renderTrackListHtml(pl.tracks, { draggable: true, playlistId: pl.id })}
    `;

    document.getElementById('btnBackPlaylist').onclick = () => { state.view = 'playlists'; renderCurrentView(); };
    document.getElementById('btnPlayPl').onclick = () => playQueue(pl.tracks, 0);
    document.getElementById('btnEditPl').onclick = () => openEditPlaylistModal(pl);
    document.getElementById('btnDelPl').onclick = async () => {
      if (confirm(`Удалить плейлист «${pl.name}»?`)) {
        await invoke('delete_playlist', { playlistId: pl.id });
        await refreshLibraryData();
        state.view = 'playlists';
        renderCurrentView();
      }
    };
    bindTrackListEvents(vc, pl.tracks, {
      playlistId: pl.id,
      onReorder: async (newOrder) => {
        pl.tracks = newOrder;
        await invoke('reorder_playlist_tracks', {
          playlistId: pl.id,
          orderedUids: newOrder.map(t => trackUid(t))
        });
        renderCurrentView();
      }
    });
    return;
  }

  if (state.view === 'liked') {
    bc.textContent = `ПОНРАВИВШИЕСЯ ТРЕКИ • ${state.likedTracks.length}`;
    vc.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
        <h2 style="font-size:18px;">Понравившиеся треки (${state.likedTracks.length})</h2>
        ${state.likedTracks.length ? '<button class="btn btn-accent" id="btnPlayAllLiked">▶ Слушать всё</button>' : ''}
      </div>
      ${renderTrackListHtml(state.likedTracks)}
    `;
    const pAll = document.getElementById('btnPlayAllLiked');
    if (pAll) pAll.onclick = () => playQueue(state.likedTracks, 0);
    bindTrackListEvents(vc, state.likedTracks);
    return;
  }

  if (state.view === 'local') {
    bc.textContent = `ЛОКАЛЬНЫЕ ФАЙЛЫ • ${state.localTracks.length}`;
    vc.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
        <h2 style="font-size:18px;">Локальная медиатека (${state.localTracks.length})</h2>
        <button class="btn" id="btnScanFolder">Выбрать папку</button>
      </div>
      ${renderTrackListHtml(state.localTracks)}
    `;
    document.getElementById('btnScanFolder').onclick = () => {
      const folder = prompt('Путь к папке с музыкой (например, D:\\Music):', localStorage.getItem('zm_local_folder') || '');
      if (folder) {
        localStorage.setItem('zm_local_folder', folder);
        invoke('scan_local_library', { folderPath: folder })
          .then(res => { state.localTracks = res; updateBadges(); renderCurrentView(); })
          .catch(err => alert(err));
      }
    };
    bindTrackListEvents(vc, state.localTracks);
    return;
  }

  if (state.view === 'offline') {
    bc.textContent = `ОФЛАЙН-ХРАНИЛИЩЕ • ${state.offlineTracks.length}`;
    vc.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:14px;">
        <h2 style="font-size:18px;">Офлайн-треки (${state.offlineTracks.length})</h2>
        ${state.offlineTracks.length ? '<button class="btn btn-accent" id="btnPlayOff">▶ Слушать офлайн</button>' : ''}
      </div>
      ${renderTrackListHtml(state.offlineTracks)}
    `;
    const b = document.getElementById('btnPlayOff');
    if (b) b.onclick = () => playQueue(state.offlineTracks, 0);
    bindTrackListEvents(vc, state.offlineTracks);
    return;
  }

  if (state.view === 'history') {
    bc.textContent = 'ИСТОРИЯ ПРОСЛУШИВАНИЙ';
    vc.innerHTML = `
      <h2 style="font-size:18px;margin-bottom:14px;">История прослушиваний</h2>
      ${renderTrackListHtml(state.historyTracks)}
    `;
    bindTrackListEvents(vc, state.historyTracks);
    return;
  }

  if (state.view === 'artist' && state.artistPage) {
    const ap = state.artistPage;
    bc.textContent = `АРТИСТ • ${ap.name.toUpperCase()}`;
    vc.innerHTML = `
      <div class="page-top-nav">
        <button class="btn" id="btnBackArtist">← Назад</button>
        <span>АРТИСТ • ${escapeHtml(ap.name)}</span>
      </div>
      <div class="hero-banner">
        <img class="hero-cover" src="${escapeHtml(ap.avatar_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
        <div class="hero-meta">
          <div style="font-size:11px;color:var(--text-muted);">${escapeHtml(ap.genre)}</div>
          <div class="hero-title">${escapeHtml(ap.name)}</div>
          <div style="display:flex;gap:8px;">
            <button class="btn btn-accent" id="btnArtistFlow">Поток по артисту</button>
            <button class="btn" id="btnArtistFav">${ap.is_favorite ? '★ В избранном' : '☆ В избранное'}</button>
          </div>
        </div>
      </div>

      ${ap.releases.length ? `
        <div class="section-title" style="margin-bottom:8px;">Альбомы и релизы (${ap.releases.length})</div>
        <div class="cards-grid-3">
          ${ap.releases.map((r, i) => `
            <div class="media-card" data-rel-idx="${i}">
              <img src="${escapeHtml(r.cover_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
              <div class="media-card-title">${escapeHtml(r.title)}</div>
            </div>
          `).join('')}
        </div>
      ` : ''}

      <div class="section-title" style="margin-bottom:8px;">Популярные треки</div>
      ${renderTrackListHtml(ap.top_tracks)}
    `;

    document.getElementById('btnBackArtist').onclick = () => { state.view = 'artists'; renderCurrentView(); };
    document.getElementById('btnArtistFlow').onclick = () => triggerZirconFlow('artist', ap.name, false);
    document.getElementById('btnArtistFav').onclick = async () => {
      ap.is_favorite = await invoke('toggle_favorite_artist', { name: ap.name, avatarUrl: ap.avatar_url });
      await refreshLibraryData();
      renderCurrentView();
    };
    vc.querySelectorAll('[data-rel-idx]').forEach(el => {
      el.onclick = () => {
        const rel = ap.releases[Number(el.dataset.relIdx)];
        openAlbumView(ap.name, rel.title, rel.cover_url);
      };
    });
    bindTrackListEvents(vc, ap.top_tracks);
    return;
  }

  if (state.view === 'album' && state.albumView) {
    const av = state.albumView;
    bc.textContent = `АЛЬБОМ • ${av.title.toUpperCase()}`;
    vc.innerHTML = `
      <div class="page-top-nav">
        <button class="btn" id="btnBackAlbum">← Назад</button>
        <span>АЛЬБОМ • ${escapeHtml(av.title)}</span>
      </div>
      <div class="hero-banner">
        <img class="hero-cover" src="${escapeHtml(av.cover_url || PLACEHOLDER_SVG)}" referrerpolicy="no-referrer" onerror="onCoverError(this)" />
        <div class="hero-meta">
          <div style="font-size:11px;color:var(--text-muted);">${escapeHtml(av.artist)}</div>
          <div class="hero-title">${escapeHtml(av.title)}</div>
          <div style="display:flex;gap:8px;">
            <button class="btn btn-accent" id="btnPlayAlbum">▶ Слушать альбом</button>
            <button class="btn" id="btnFavAlbum">☆ В избранное</button>
          </div>
        </div>
      </div>
      ${renderTrackListHtml(av.tracks)}
    `;
    document.getElementById('btnBackAlbum').onclick = () => { state.view = state.artistPage ? 'artist' : 'home'; renderCurrentView(); };
    document.getElementById('btnPlayAlbum').onclick = () => playQueue(av.tracks, 0);
    document.getElementById('btnFavAlbum').onclick = async () => {
      await invoke('toggle_favorite_album', { title: av.title, artist: av.artist, coverUrl: av.cover_url });
      await refreshLibraryData();
      alert('Альбом добавлен в избранное');
    };
    bindTrackListEvents(vc, av.tracks);
    return;
  }

  if (state.view === 'settings') {
    bc.textContent = 'НАСТРОЙКИ И ИНФОРМАЦИЯ • ZIRCONMUSIC V0.4.0';
    const usedMb = (state.cacheInfo.total_bytes / (1024 * 1024)).toFixed(1);
    const curColors = state.themeKey === 'custom' && state.customColors
      ? state.customColors
      : (THEME_PRESETS[state.themeKey] || THEME_PRESETS.opencode);

    vc.innerHTML = `
      <div class="settings-tabs">
        <button class="btn ${state.settingsTab === 'general' ? 'btn-accent' : ''}" data-stab="general">Основные и Сеть</button>
        <button class="btn ${state.settingsTab === 'custom' ? 'btn-accent' : ''}" data-stab="custom">Кастомизация и Обои</button>
        <button class="btn ${state.settingsTab === 'about' ? 'btn-accent' : ''}" data-stab="about">О приложении и Тестеры</button>
      </div>

      ${state.settingsTab === 'general' ? `
        <div class="card-box">
          <strong>Импорт медиатеки из прошлой версии (.db)</strong>
          <div style="font-size:12px;color:var(--text-muted);">
            Выберите старый файл <code>omnimusic.db</code> (из <code>%APPDATA%\\com.omnimusic.app</code> или <code>%APPDATA%\\com.tauri.dev</code>) или вставьте путь к нему:
          </div>
          <div style="display:flex;gap:8px;flex-wrap:wrap;">
            <button class="btn btn-accent" id="btnPickDbFile">Выбрать файл .db с ПК</button>
            <button class="btn" id="btnForceMigrate">Автопоиск в AppData</button>
            <input type="file" id="fileDbImportInput" accept=".db,.sqlite,.sqlite3" style="display:none;" />
          </div>
          <div style="display:flex;gap:8px;">
            <input type="text" class="input-text" id="inpManualDbPath" style="flex:1;" placeholder="C:\\Users\\...\\AppData\\Roaming\\...\\omnimusic.db" />
            <button class="btn" id="btnImportDbPath">Загрузить по пути</button>
          </div>
        </div>

        <div class="card-box">
          <strong>Воспроизведение и Интеграции</strong>
          <div style="font-size:12px;color:var(--text-muted);">Сетевой режим: <strong style="color:var(--text-main);">${escapeHtml(state.networkStatus)}</strong></div>
          <div class="field-row">
            <span>Ручной прокси (например, http://127.0.0.1:10809)</span>
            <input type="text" class="input-text" id="inpProxy" value="${escapeHtml(state.tokens.custom_proxy)}" placeholder="Пусто = автоопределение" />
          </div>
          <label style="display:flex;align-items:center;gap:8px;font-size:12px;cursor:pointer;">
            <input type="checkbox" id="chkDiscord" ${state.discordEnabled ? 'checked' : ''} />
            Discord Rich Presence (показывать текущий трек в профиле)
          </label>
          <div><button class="btn btn-accent" id="btnSaveNet">Сохранить сетевые настройки</button></div>
        </div>

        <div class="card-box">
          <strong>Офлайн-хранилище (${usedMb} МБ / ${state.cacheInfo.track_count} треков)</strong>
          <div class="field-row">
            <span>Лимит кэша (МБ, 0 = без лимита)</span>
            <input type="number" class="input-text" id="inpCacheLimit" value="${state.cacheInfo.limit_mb}" />
          </div>
          <div style="display:flex;gap:8px;">
            <button class="btn" id="btnSaveCache">Применить лимит</button>
            <button class="btn btn-danger" id="btnClearCache">Очистить</button>
          </div>
        </div>
      ` : ''}

      ${state.settingsTab === 'custom' ? `
        <div class="card-box">
          <strong>Цветовая схема интерфейса</strong>
          <div class="field-row">
            <span>Готовый пресет</span>
            <select class="input-text" id="themePresetSelect">
              ${Object.entries(THEME_PRESETS).map(([k, v]) => `<option value="${k}" ${state.themeKey === k ? 'selected' : ''}>${v.name}</option>`).join('')}
              <option value="custom" ${state.themeKey === 'custom' ? 'selected' : ''}>Своя палитра</option>
            </select>
          </div>
          <div style="display:grid;grid-template-columns:repeat(4,1fr);gap:8px;font-size:12px;">
            <label class="field-row">Фон <input type="color" id="colBgMain" value="${curColors.bgMain}" /></label>
            <label class="field-row">Панели <input type="color" id="colBgPanel" value="${curColors.bgPanel}" /></label>
            <label class="field-row">Границы <input type="color" id="colBorder" value="${curColors.border}" /></label>
            <label class="field-row">Акцент <input type="color" id="colAccent" value="${curColors.accent}" /></label>
          </div>
          <label style="display:flex;align-items:center;gap:8px;font-size:12px;cursor:pointer;">
            <input type="checkbox" id="chkDynAccent" ${state.dynamicAccent ? 'checked' : ''} />
            Динамический акцент под цвет обложки играющего трека
          </label>
        </div>

        <div class="card-box">
          <strong>Своя картинка на фон (Обои)</strong>
          <div class="field-row">
            <span>Прямая ссылка на картинку (URL) или выбор файла с ПК</span>
            <input type="text" class="input-text" id="inpWallpaperUrl" value="${state.wallpaperUrl.startsWith('data:') ? '' : escapeHtml(state.wallpaperUrl)}" placeholder="https://... или выберите файл ниже" />
          </div>
          <div style="display:flex;gap:8px;flex-wrap:wrap;">
            <button class="btn btn-accent" id="btnApplyWpUrl">Применить ссылку</button>
            <button class="btn" id="btnPickWpFile">Выбрать файл с ПК</button>
            <button class="btn btn-danger" id="btnClearWp">Убрать обои</button>
            <input type="file" id="fileWallpaperInput" accept="image/*" style="display:none;" />
          </div>
          <div class="field-row">
            <span>Затемнение фона (${Math.round(state.wallpaperDim * 100)}%)</span>
            <input type="range" id="wpDimSlider" min="0.2" max="0.95" step="0.05" value="${state.wallpaperDim}" />
          </div>
        </div>
      ` : ''}

      ${state.settingsTab === 'about' ? `
        <div class="card-box">
          <strong>О приложении ZirconMusic</strong>
          <div style="font-size:12px;color:var(--text-muted);line-height:1.6;">
            Версия клиента: <strong style="color:var(--text-main);">ZirconMusic 0.4.0 (2026)</strong><br/>
            Архитектура: <strong style="color:var(--text-main);">Tauri v2 • Rust • Web Audio API</strong><br/>
            Медиатека: <strong style="color:var(--text-main);">${state.likedTracks.length} лайков • ${state.favoriteArtists.length} артистов • ${state.playlists.length} плейлистов</strong>
          </div>
        </div>

        <div class="card-box" style="border-color:var(--accent);">
          <strong>Бета-тестеры и благодарности</strong>
          <div style="font-size:13px;line-height:1.6;">
            Особая благодарность <strong>Глебу</strong> и <strong>Славе</strong> за активное бета-тестирование, поиск багов и идеи новых функций для ZirconMusic!
          </div>
        </div>
      ` : ''}
    `;

    vc.querySelectorAll('[data-stab]').forEach(btn => {
      btn.onclick = () => { state.settingsTab = btn.dataset.stab; renderCurrentView(); };
    });

    if (state.settingsTab === 'general') {
      document.getElementById('btnPickDbFile').onclick = () => document.getElementById('fileDbImportInput').click();
      document.getElementById('fileDbImportInput').onchange = async (e) => {
        const file = e.target.files[0];
        if (!file) return;
        try {
          const buf = await file.arrayBuffer();
          const msg = await invoke('import_sqlite_bytes', { bytes: Array.from(new Uint8Array(buf)) });
          await refreshLibraryData();
          alert(msg);
          renderCurrentView();
        } catch (err) {
          alert(err);
        }
      };
      document.getElementById('btnImportDbPath').onclick = async () => {
        const p = document.getElementById('inpManualDbPath').value.trim();
        if (!p) return;
        try {
          const msg = await invoke('import_sqlite_path', { filePath: p });
          await refreshLibraryData();
          alert(msg);
          renderCurrentView();
        } catch (err) {
          alert(err);
        }
      };
      document.getElementById('btnForceMigrate').onclick = async () => {
        try {
          const msg = await invoke('force_migrate_omnimusic');
          await refreshLibraryData();
          alert(msg);
          renderCurrentView();
        } catch (e) {
          alert(e);
        }
      };
      document.getElementById('chkDiscord').onchange = (e) => {
        state.discordEnabled = e.target.checked;
        localStorage.setItem('zm_discord', String(state.discordEnabled));
      };
      document.getElementById('btnSaveNet').onclick = async () => {
        state.tokens.custom_proxy = document.getElementById('inpProxy').value.trim();
        await invoke('save_tokens', { tokens: state.tokens });
        state.networkStatus = await invoke('get_network_status');
        renderCurrentView();
      };
      document.getElementById('btnSaveCache').onclick = async () => {
        const lim = Math.max(0, Number(document.getElementById('inpCacheLimit').value) || 0);
        await invoke('set_cache_limit', { limitMb: lim });
        state.cacheInfo = await invoke('get_cache_info');
        renderCurrentView();
      };
      document.getElementById('btnClearCache').onclick = async () => {
        if (confirm('Удалить все скачанные офлайн-треки с диска?')) {
          await invoke('clear_offline_cache');
          await refreshLibraryData();
          renderCurrentView();
        }
      };
    } else if (state.settingsTab === 'custom') {
      document.getElementById('themePresetSelect').onchange = (e) => {
        state.themeKey = e.target.value;
        localStorage.setItem('zm_theme_key', state.themeKey);
        applySavedTheme();
        renderCurrentView();
      };
      ['colBgMain', 'colBgPanel', 'colBorder', 'colAccent'].forEach(id => {
        document.getElementById(id).onchange = () => {
          state.themeKey = 'custom';
          state.customColors = {
            bgMain: document.getElementById('colBgMain').value,
            bgPanel: document.getElementById('colBgPanel').value,
            bgElev: document.getElementById('colBgPanel').value,
            border: document.getElementById('colBorder').value,
            accent: document.getElementById('colAccent').value
          };
          localStorage.setItem('zm_theme_key', 'custom');
          localStorage.setItem('zm_custom_colors', JSON.stringify(state.customColors));
          applySavedTheme();
        };
      });
      document.getElementById('chkDynAccent').onchange = (e) => {
        state.dynamicAccent = e.target.checked;
        localStorage.setItem('zm_dyn_accent', String(state.dynamicAccent));
        if (state.dynamicAccent && state.currentTrack) extractCoverAccent(state.currentTrack.cover_url);
        else applySavedTheme();
      };
      document.getElementById('btnApplyWpUrl').onclick = () => {
        const u = document.getElementById('inpWallpaperUrl').value.trim();
        state.wallpaperUrl = u;
        localStorage.setItem('zm_wallpaper', u);
        applyWallpaper();
      };
      document.getElementById('btnPickWpFile').onclick = () => document.getElementById('fileWallpaperInput').click();
      document.getElementById('fileWallpaperInput').onchange = (e) => {
        const file = e.target.files[0];
        if (!file) return;
        const reader = new FileReader();
        reader.onload = () => {
          state.wallpaperUrl = reader.result;
          try {
            localStorage.setItem('zm_wallpaper', state.wallpaperUrl);
          } catch (_) {
            alert('Картинка применена (файл слишком большой для сохранения между перезапусками).');
          }
          applyWallpaper();
        };
        reader.readAsDataURL(file);
      };
      document.getElementById('btnClearWp').onclick = () => {
        state.wallpaperUrl = '';
        localStorage.removeItem('zm_wallpaper');
        applyWallpaper();
      };
      document.getElementById('wpDimSlider').oninput = (e) => {
        state.wallpaperDim = parseFloat(e.target.value);
        localStorage.setItem('zm_wallpaper_dim', String(state.wallpaperDim));
        applyWallpaper();
      };
    }
  }
}

function bindTrackListEvents(container, tracks, opts = {}) {
  container.querySelectorAll('[data-action]').forEach(el => {
    el.onclick = async (e) => {
      e.stopPropagation();
      const action = el.dataset.action;
      const idx = Number(el.dataset.idx);
      const track = tracks[idx];

      if (action === 'play') {
        await playQueue(tracks, idx);
      } else if (action === 'open-artist') {
        await openArtistPage(el.dataset.artist, null, el.dataset.hint);
      } else if (action === 'flow-track') {
        await triggerZirconFlow('track', track, false);
      } else if (action === 'like') {
        await invoke('toggle_like', { track });
        await refreshLibraryData();
        updateNowPlayingUI();
        renderCurrentView();
      } else if (action === 'offline') {
        const uid = trackUid(track);
        if (state.offlineSet.has(uid)) {
          await invoke('delete_offline_track', { track });
        } else {
          el.textContent = '…';
          await invoke('download_track_offline', { track }).catch(err => alert(err));
        }
        await refreshLibraryData();
        updateNowPlayingUI();
        renderCurrentView();
      } else if (action === 'add-pl') {
        openAddToPlaylistModal(track);
      } else if (action === 'rm-pl' && opts.playlistId) {
        await invoke('remove_track_from_playlist', { playlistId: opts.playlistId, track });
        await refreshLibraryData();
        renderCurrentView();
      }
    };
  });

  if (opts.onReorder) {
    let dragFromIdx = -1;
    container.querySelectorAll('.track-row[draggable="true"]').forEach(row => {
      row.ondragstart = () => { dragFromIdx = Number(row.dataset.idx); };
      row.ondragover = (e) => { e.preventDefault(); row.classList.add('drag-over'); };
      row.ondragleave = () => row.classList.remove('drag-over');
      row.ondrop = (e) => {
        e.preventDefault();
        row.classList.remove('drag-over');
        const toIdx = Number(row.dataset.idx);
        if (dragFromIdx !== -1 && dragFromIdx !== toIdx) {
          const copy = [...tracks];
          const [moved] = copy.splice(dragFromIdx, 1);
          copy.splice(toIdx, 0, moved);
          opts.onReorder(copy);
        }
      };
    });
  }
}

async function openArtistPage(artistName, artistId = null, hintTrack = null) {
  try {
    state.artistPage = await invoke('get_artist_page', { artistName, artistId, hintTrack });
    state.view = 'artist';
    renderCurrentView();
  } catch (e) {
    alert(e);
  }
}

async function openAlbumView(artist, title, coverUrl) {
  const tracks = await invoke('get_album_tracks', { artist, title });
  state.albumView = { artist, title, cover_url: coverUrl, tracks };
  state.view = 'album';
  renderCurrentView();
}

/* ==================== ТЕКСТ ПЕСНИ И ZEN РЕЖИМ ==================== */

async function loadLyricsForTrack(track) {
  state.lyricsPlain = null;
  state.lyricsSynced = [];
  state.lyricsTranslation = '';
  renderLyricsBox();

  try {
    const res = await invoke('fetch_lyrics', { artist: track.artist, title: track.title });
    state.lyricsPlain = res.plain_lyrics || null;
    if (res.synced_lyrics) state.lyricsSynced = parseLrc(res.synced_lyrics);
  } catch (_) {}
  renderLyricsBox();
}

function parseLrc(lrcText) {
  const lines = [];
  const re = /\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\](.*)/;
  for (const raw of lrcText.split('\n')) {
    const m = raw.match(re);
    if (m) {
      const sec = Number(m[1]) * 60 + Number(m[2]) + (m[3] ? Number(m[3].padEnd(3, '0')) / 1000 : 0);
      lines.push({ time: sec, text: m[4].trim() });
    }
  }
  return lines;
}

function renderLyricsBox() {
  const box = document.getElementById('rightLyricsBox');
  if (!state.lyricsSynced.length && !state.lyricsPlain) {
    box.innerHTML = `<div style="font-size:12px;color:var(--text-muted);">Текст для этого трека не найден.</div>`;
    return;
  }

  const linesHtml = state.lyricsSynced.length
    ? state.lyricsSynced.map((l, i) => `<div class="lyric-line" data-lidx="${i}" data-time="${l.time}">${escapeHtml(l.text || '♪')}</div>`).join('')
    : `<div style="white-space:pre-line;font-size:13px;line-height:1.55;color:var(--text-muted);">${escapeHtml(state.lyricsPlain)}</div>`;

  box.innerHTML = `
    ${state.lyricsTranslation ? `<div style="padding:8px;background:var(--bg-elevated);border:1px solid var(--border);font-size:12px;white-space:pre-line;margin-bottom:10px;">${escapeHtml(state.lyricsTranslation)}</div>` : ''}
    ${linesHtml}
  `;

  box.querySelectorAll('.lyric-line[data-time]').forEach(el => {
    el.onclick = () => { audio.currentTime = Number(el.dataset.time); };
  });
}

function highlightSyncedLyric(curSec) {
  if (!state.lyricsSynced.length) return;
  let activeIdx = -1;
  for (let i = 0; i < state.lyricsSynced.length; i++) {
    if (curSec >= state.lyricsSynced[i].time) activeIdx = i;
    else break;
  }
  document.querySelectorAll('.lyric-line[data-lidx]').forEach(el => {
    const isAct = Number(el.dataset.lidx) === activeIdx;
    if (isAct && !el.classList.contains('active')) {
      el.classList.add('active');
      el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    } else if (!isAct) {
      el.classList.remove('active');
    }
  });
}

/* ==================== МОДАЛЬНЫЕ ОКНА (EQ, ПРОФИЛЬ, ИТОГИ, ZEN) ==================== */

function openModal(html) {
  const overlay = document.getElementById('modalOverlay');
  const box = document.getElementById('modalBox');
  box.innerHTML = html;
  overlay.classList.add('open');
  overlay.onclick = (e) => { if (e.target === overlay) closeModal(); };
}

function closeModal() {
  document.getElementById('modalOverlay').classList.remove('open');
}

function openEqualizerModal() {
  const indices = state.eqMode === 'extended' ? EQ_FREQS_10.map((_, i) => i) : EQ_INDICES_5;

  openModal(`
    <div class="modal-head">
      <strong>Эквалайзер и Master Gain</strong>
      <div style="display:flex;gap:6px;">
        <button class="btn ${state.eqMode === 'basic' ? 'btn-accent' : ''}" id="eqModeBasic">Базовый (5)</button>
        <button class="btn ${state.eqMode === 'extended' ? 'btn-accent' : ''}" id="eqModeExt">Расширенный (10)</button>
      </div>
    </div>

    <div class="field-row">
      <span>Master Gain (Общее усиление): <strong id="masterGainLabel">${state.masterGainDb > 0 ? '+' : ''}${state.masterGainDb} дБ</strong></span>
      <input type="range" id="masterGainSlider" min="-12" max="12" step="0.5" value="${state.masterGainDb}" />
    </div>

    <div class="eq-bars">
      ${indices.map(idx => {
        const f = EQ_FREQS_10[idx];
        const label = f >= 1000 ? `${f / 1000}k` : `${f}`;
        return `
          <div class="eq-col">
            <input type="range" class="eq-band-slider" data-bidx="${idx}" min="-12" max="12" step="0.5" value="${state.eqGains[idx] || 0}" />
            <span style="font-size:10px;color:var(--text-muted);">${label}</span>
          </div>
        `;
      }).join('')}
    </div>

    <div style="display:flex;justify-content:space-between;">
      <button class="btn" id="btnEqReset">Сбросить в 0 дБ</button>
      <button class="btn btn-accent" onclick="closeModal()">Готово</button>
    </div>
  `);

  document.getElementById('eqModeBasic').onclick = () => { state.eqMode = 'basic'; applyMasterAndEq(); openEqualizerModal(); };
  document.getElementById('eqModeExt').onclick = () => { state.eqMode = 'extended'; applyMasterAndEq(); openEqualizerModal(); };

  document.getElementById('masterGainSlider').oninput = (e) => {
    state.masterGainDb = parseFloat(e.target.value);
    document.getElementById('masterGainLabel').textContent = `${state.masterGainDb > 0 ? '+' : ''}${state.masterGainDb} дБ`;
    applyMasterAndEq();
  };

  document.querySelectorAll('.eq-band-slider').forEach(sl => {
    sl.oninput = () => {
      state.eqGains[Number(sl.dataset.bidx)] = parseFloat(sl.value);
      applyMasterAndEq();
    };
  });

  document.getElementById('btnEqReset').onclick = () => {
    state.eqGains = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    state.masterGainDb = 0;
    applyMasterAndEq();
    openEqualizerModal();
  };
}

function openProfileModal() {
  openModal(`
    <div class="modal-head">
      <strong>Профиль ZirconMusic и Резервная копия</strong>
      <button class="pill-btn" onclick="closeModal()">✕</button>
    </div>
    <div class="field-row">
      <span>Никнейм</span>
      <input type="text" class="input-text" id="profNick" value="${escapeHtml(state.profile.nickname)}" />
    </div>
    <div class="field-row">
      <span>Статус / Описание</span>
      <input type="text" class="input-text" id="profBio" value="${escapeHtml(state.profile.bio)}" />
    </div>
    <button class="btn btn-accent" id="btnSaveProfile">Сохранить профиль</button>

    <div style="border-top:1px solid var(--border);padding-top:10px;display:flex;flex-direction:column;gap:8px;">
      <span style="font-size:12px;color:var(--text-muted);">Экспорт / Импорт медиатеки (.JSON)</span>
      <div style="display:flex;gap:8px;">
        <button class="btn" id="btnExportJson">Экспорт .JSON</button>
        <button class="btn" id="btnImportJson">Импорт .JSON</button>
        <input type="file" id="fileImportInput" accept=".json" style="display:none;" />
      </div>
    </div>
  `);

  document.getElementById('btnSaveProfile').onclick = async () => {
    state.profile = {
      nickname: document.getElementById('profNick').value.trim() || 'Слушатель Zircon',
      bio: document.getElementById('profBio').value.trim(),
      avatar_url: ''
    };
    await invoke('save_user_profile', { profile: state.profile });
    updateBadges();
    closeModal();
  };

  document.getElementById('btnExportJson').onclick = async () => {
    const jsonStr = await invoke('export_library_backup');
    const blob = new Blob([jsonStr], { type: 'application/json' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = `ZirconMusic_Backup_${new Date().toISOString().slice(0, 10)}.json`;
    a.click();
  };

  document.getElementById('btnImportJson').onclick = () => document.getElementById('fileImportInput').click();
  document.getElementById('fileImportInput').onchange = async (e) => {
    const file = e.target.files[0];
    if (!file) return;
    const text = await file.text();
    const msg = await invoke('import_library_backup', { jsonStr: text });
    await refreshLibraryData();
    alert(msg);
    closeModal();
  };
}

async function openWrappedModal() {
  try {
    const stats = await invoke('get_wrapped_stats');
    openModal(`
      <div class="modal-head">
        <strong>Zircon Wrapped • Итоги прослушиваний</strong>
        <button class="pill-btn" onclick="closeModal()">✕</button>
      </div>

      <div style="background:var(--bg-main);border:1px solid var(--accent);padding:16px;display:flex;flex-direction:column;gap:12px;">
        <div style="display:flex;justify-content:space-between;align-items:center;">
          <span style="font-weight:800;letter-spacing:0.1em;font-size:12px;">ZIRCONMUSIC WRAPPED</span>
          <span style="font-size:12px;color:var(--text-muted);">${escapeHtml(state.profile.nickname)}</span>
        </div>
        <div style="display:flex;gap:20px;">
          <div><div style="font-size:22px;font-weight:800;color:var(--accent);">${stats.total_minutes}</div><div style="font-size:11px;color:var(--text-muted);">минут музыки</div></div>
          <div><div style="font-size:22px;font-weight:800;">${stats.total_plays}</div><div style="font-size:11px;color:var(--text-muted);">прослушиваний</div></div>
          <div><div style="font-size:22px;font-weight:800;">${state.likedTracks.length}</div><div style="font-size:11px;color:var(--text-muted);">лайков</div></div>
        </div>
        <div>
          <div style="font-size:11px;text-transform:uppercase;color:var(--text-muted);margin-bottom:4px;">Топ исполнителей</div>
          ${stats.top_artists.map((a, i) => `<div style="font-size:12px;">${i + 1}. <strong>${escapeHtml(a.name)}</strong> (${a.plays})</div>`).join('') || '<div style="font-size:12px;color:var(--text-muted);">Послушайте пару треков для статистики</div>'}
        </div>
        <div>
          <div style="font-size:11px;text-transform:uppercase;color:var(--text-muted);margin-bottom:4px;">Топ треков</div>
          ${stats.top_tracks.map((t, i) => `<div style="font-size:12px;">${i + 1}. <strong>${escapeHtml(t.title)}</strong> — ${escapeHtml(t.artist)}</div>`).join('') || '<div style="font-size:12px;color:var(--text-muted);">Пока нет данных</div>'}
        </div>
      </div>

      <button class="btn btn-accent" id="btnCopyWrapped">Скопировать карточку для друзей</button>
    `);

    document.getElementById('btnCopyWrapped').onclick = async () => {
      const summary = `ZirconMusic Wrapped (${state.profile.nickname})\nМинут в музыке: ${stats.total_minutes} | Прослушиваний: ${stats.total_plays}\nТоп артисты: ${stats.top_artists.map(a => a.name).join(', ') || '—'}\nТоп треки: ${stats.top_tracks.map(t => `${t.artist} - ${t.title}`).join('; ') || '—'}`;
      await navigator.clipboard.writeText(summary);
      alert('Сводка скопирована в буфер обмена!');
    };
  } catch (err) {
    alert('Ошибка загрузки итогов: ' + err);
  }
}

function openAddToPlaylistModal(track) {
  openModal(`
    <div class="modal-head">
      <strong>Добавить в плейлист</strong>
      <button class="pill-btn" onclick="closeModal()">✕</button>
    </div>
    <div style="display:flex;flex-direction:column;gap:6px;">
      ${state.playlists.map(p => `<button class="btn" data-add-pid="${p.id}">${escapeHtml(p.name)} (${p.tracks.length})</button>`).join('') || '<div style="font-size:12px;color:var(--text-muted);">Сначала создайте плейлист в разделе «Плейлисты».</div>'}
    </div>
  `);
  document.querySelectorAll('[data-add-pid]').forEach(btn => {
    btn.onclick = async () => {
      await invoke('add_track_to_playlist', { playlistId: Number(btn.dataset.addPid), track });
      await refreshLibraryData();
      closeModal();
    };
  });
}

function openEditPlaylistModal(pl) {
  openModal(`
    <div class="modal-head">
      <strong>Редактировать плейлист</strong>
      <button class="pill-btn" onclick="closeModal()">✕</button>
    </div>
    <div class="field-row"><span>Название</span><input type="text" class="input-text" id="edPlName" value="${escapeHtml(pl.name)}" /></div>
    <div class="field-row"><span>Обложка (URL)</span><input type="text" class="input-text" id="edPlCover" value="${escapeHtml(pl.cover_url)}" /></div>
    <button class="btn btn-accent" id="btnSavePl">Сохранить</button>
  `);
  document.getElementById('btnSavePl').onclick = async () => {
    await invoke('update_playlist', {
      playlistId: pl.id,
      name: document.getElementById('edPlName').value.trim() || pl.name,
      coverUrl: document.getElementById('edPlCover').value.trim()
    });
    await refreshLibraryData();
    renderCurrentView();
    closeModal();
  };
}

/* ==================== ЗАГРУЗКА ДАННЫХ И СОБЫТИЯ ==================== */

async function refreshLibraryData() {
  const [liked, offline, history, artists, albums, playlists, cache] = await Promise.all([
    invoke('get_liked_tracks'),
    invoke('get_offline_tracks'),
    invoke('get_history_tracks'),
    invoke('get_favorite_artists'),
    invoke('get_favorite_albums'),
    invoke('get_playlists'),
    invoke('get_cache_info')
  ]);

  state.likedTracks = liked;
  state.likedSet = new Set(liked.map(trackUid));
  state.offlineTracks = offline;
  state.offlineSet = new Set(offline.map(trackUid));
  state.historyTracks = history;
  state.favoriteArtists = artists;
  state.favoriteAlbums = albums;
  state.playlists = playlists;
  state.cacheInfo = cache;
  updateBadges();
}

async function performSearch(q) {
  state.searchQuery = q.trim();
  if (!state.searchQuery) return;
  state.view = 'search';
  renderCurrentView();

  const [artists, tracks] = await Promise.all([
    invoke('search_artists', { query: state.searchQuery }),
    invoke('unified_search', { query: state.searchQuery })
  ]);
  state.searchArtists = artists;
  state.searchTracks = tracks;
  renderCurrentView();
}

window.addEventListener('DOMContentLoaded', async () => {
  applySavedTheme();
  applyWallpaper();
  updateNowPlayingUI();
  startVisualizersLoop();

  document.querySelectorAll('.nav-item[data-view]').forEach(el => {
    el.onclick = () => {
      state.view = el.dataset.view;
      renderCurrentView();
    };
  });

  document.querySelectorAll('.vis-tab').forEach(el => {
    el.onclick = () => switchRightVisMode(el.dataset.vmode);
  });

  window.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      state.view = 'search';
      renderCurrentView();
    }
  });

  document.getElementById('btnQuickSearch').onclick = () => { state.view = 'search'; renderCurrentView(); };
  document.getElementById('btnTopSearch').onclick = () => { state.view = 'search'; renderCurrentView(); };
  document.getElementById('btnOpenProfile').onclick = openProfileModal;
  document.getElementById('btnOpenWrapped').onclick = openWrappedModal;
  document.getElementById('btnEq').onclick = openEqualizerModal;

  document.getElementById('btnToggleRight').onclick = () => {
    document.getElementById('rightDrawer').classList.toggle('open');
  };

  document.getElementById('btnMiniPlayer').onclick = async () => {
    state.miniMode = true;
    document.body.classList.add('mini-mode');
    await invoke('toggle_mini_player', { enabled: true });
  };
  document.getElementById('btnExpandMini').onclick = async () => {
    state.miniMode = false;
    document.body.classList.remove('mini-mode');
    await invoke('toggle_mini_player', { enabled: false });
  };

  document.getElementById('btnPlayPause').onclick = () => {
    if (!audio.src) return;
    if (audio.paused) {
      initWebAudio();
      audio.play();
      document.getElementById('btnPlayPause').textContent = '⏸';
      syncDiscordRpc(true);
    } else {
      audio.pause();
      document.getElementById('btnPlayPause').textContent = '▶';
      syncDiscordRpc(false);
    }
  };

  document.getElementById('btnNext').onclick = playNext;
  document.getElementById('btnPrev').onclick = playPrev;

  document.getElementById('btnShuffle').onclick = (e) => {
    state.shuffle = !state.shuffle;
    e.currentTarget.classList.toggle('active', state.shuffle);
  };
  document.getElementById('btnRepeat').onclick = (e) => {
    state.repeat = !state.repeat;
    e.currentTarget.classList.toggle('active', state.repeat);
  };

  document.getElementById('btnRightLike').onclick = async () => {
    if (!state.currentTrack) return;
    await invoke('toggle_like', { track: state.currentTrack });
    await refreshLibraryData();
    updateNowPlayingUI();
    renderCurrentView();
  };
  document.getElementById('btnRightDownload').onclick = async () => {
    if (!state.currentTrack || state.currentTrack.source === 'local') return;
    const uid = trackUid(state.currentTrack);
    if (state.offlineSet.has(uid)) {
      await invoke('delete_offline_track', { track: state.currentTrack });
    } else {
      await invoke('download_track_offline', { track: state.currentTrack }).catch(err => alert(err));
    }
    await refreshLibraryData();
    updateNowPlayingUI();
  };
  document.getElementById('btnRightAddPl').onclick = () => {
    if (state.currentTrack) openAddToPlaylistModal(state.currentTrack);
  };

  document.getElementById('btnTranslateRu').onclick = async () => {
    const srcText = state.lyricsSynced.length
      ? state.lyricsSynced.map(l => l.text).join('\n')
      : state.lyricsPlain;
    if (!srcText) return;
    try {
      state.lyricsTranslation = await invoke('translate_lyrics', { text: srcText });
      renderLyricsBox();
    } catch (e) {
      alert(e);
    }
  };

  document.getElementById('btnZenLyrics').onclick = () => {
    const src = state.lyricsSynced.length
      ? state.lyricsSynced.map(l => l.text).join('\n')
      : (state.lyricsPlain || 'Текст отсутствует');
    openModal(`
      <div class="modal-head">
        <strong>${escapeHtml(state.currentTrack?.title || 'Текст песни')}</strong>
        <button class="pill-btn" onclick="closeModal()">✕</button>
      </div>
      <div style="white-space:pre-line;font-size:15px;line-height:1.7;text-align:center;padding:12px 0;">${escapeHtml(src)}</div>
    `);
  };

  document.getElementById('btnSoundMode').onclick = () => {
    initWebAudio();
    const order = ['normal', 'slowed', 'nightcore'];
    const next = order[(order.indexOf(state.soundMode) + 1) % order.length];
    applySoundMode(next);
  };

  document.getElementById('btnFlowPill').onclick = () => triggerZirconFlow('personal', null, false);

  document.getElementById('btnSleepTimer').onclick = (e) => {
    if (state.sleepTimerId) {
      clearTimeout(state.sleepTimerId);
      state.sleepTimerId = null;
      e.currentTarget.textContent = 'Сон';
      e.currentTarget.classList.remove('active');
      return;
    }
    const mins = Number(prompt('Через сколько минут поставить плеер на паузу?', '30'));
    if (mins > 0) {
      e.currentTarget.textContent = `Сон ${mins}м`;
      e.currentTarget.classList.add('active');
      state.sleepTimerId = setTimeout(() => {
        audio.pause();
        document.getElementById('btnPlayPause').textContent = '▶';
        state.sleepTimerId = null;
        document.getElementById('btnSleepTimer').textContent = 'Сон';
        document.getElementById('btnSleepTimer').classList.remove('active');
      }, mins * 60 * 1000);
    }
  };

  document.getElementById('seekBar').oninput = (e) => {
    const dur = audio.duration || state.currentTrack?.duration_sec || 0;
    if (dur > 0) audio.currentTime = (Number(e.target.value) / 100) * dur;
  };
  document.getElementById('volumeSlider').oninput = (e) => { audio.volume = Number(e.target.value); };
  document.getElementById('btnMute').onclick = (e) => {
    audio.muted = !audio.muted;
    e.currentTarget.textContent = audio.muted ? '🔇' : '🔊';
  };

  listen('tray-action', (event) => {
    const act = event.payload;
    if (act === 'play_pause') document.getElementById('btnPlayPause').click();
    else if (act === 'next') playNext();
    else if (act === 'prev') playPrev();
    else if (act === 'like') document.getElementById('btnRightLike').click();
  }).catch(() => {});

  state.profile = await invoke('get_user_profile');
  state.tokens = await invoke('load_tokens');
  state.networkStatus = await invoke('get_network_status');
  await refreshLibraryData();
  renderCurrentView();
});