(() => {
  'use strict';

  const MAX_IMPORT_BYTES = 4 * 1024 * 1024;
  const PREFERENCES_KEY = 'offline-reader.preferences.v1';
  const LIBRARY_LOADING = 'Loading saved library…';
  const LIBRARY_OPENING = 'Opening saved content from disk…';
  const LIBRARY_RESTORE_REFRESHING = 'Library bundle imported. Refreshing the library view…';
  const $ = (selector) => document.querySelector(selector);
  const ui = {
    connection: $('#connection-status'), dot: $('.status-dot'), form: $('#browse-form'), input: $('#subreddit-input'),
    cacheSearch: $('#cache-search-input'), cacheSearchForm: $('#header-search-form'), cacheSearchSubmit: $('#header-search-submit'), cacheSearchClear: $('#cache-search-clear'),
    cacheSearchResults: $('#cache-search-results'), cacheSearchStatus: $('#cache-search-status'), cacheSearchRetry: $('#cache-search-retry'), cacheSearchList: $('#cache-search-list'),
    browse: $('#browse-submit'), browseRefresh: $('#browse-refresh'),
    fetchAllMedia: $('#fetch-all-media'), fetchAllMediaStatus: $('#fetch-all-media-status'),
    newBrowseTab: $('#new-browse-tab'),
    list: $('#thread-list'), count: $('#thread-count'), empty: $('#empty-state'), state: $('#reader-state'),
    listingPagination: $('#listing-pagination'), listingPaginationStatus: $('#listing-pagination-status'),
    listingLoadMore: $('#listing-load-more'), listingSentinel: $('#listing-sentinel'),
    feedback: $('#reader-feedback'), view: $('#thread-view'), diagnostics: $('#diagnostics'), detail: $('#diagnostics-detail'),
    diagnosticsStatus: $('#diagnostics-status'), diagnosticsRefresh: $('#diagnostics-refresh'), diagnosticsCopy: $('#diagnostics-copy'), diagnosticsExport: $('#diagnostics-export'),
    supportExport: $('#support-export'), performanceSummary: $('#performance-summary'), theme: $('#theme-select'), accent: $('#accent-select'),
    trustRecoveryPanel: $('#trust-recovery-panel'), trustRecoveryButton: $('#trust-recovery-button'), trustRecoveryStatus: $('#trust-recovery-status'),
    mode: $('#diagnostic-mode'), demo: $('#demo-import'), fileButton: $('#file-import'), file: $('#json-file'),
    clear: $('#clear-cache'), toast: $('#toast'),
    browsePanel: $('#browse-panel'), readerPanel: $('#reader-panel'), libraryPanel: $('#library-panel'), tabs: [...document.querySelectorAll('[data-tab]')],
    subreddits: $('#subreddit-list'), subredditEmpty: $('#subreddit-empty'), subredditOrder: $('#subreddit-order'), publicHome: $('#public-home'),
    subredditGroupFilter: $('#subreddit-group-filter'),
    favoriteCurrent: $('#favorite-current'), currentSubreddit: $('#current-subreddit'),
    postSort: $('#post-sort'), topPeriod: $('#top-period'), sortContractNote: $('#sort-contract-note'),
    mediaPresentation: $('#media-presentation'), diagnosticsDialog: $('#diagnostics-dialog'),
    readerTextScale: $('#reader-text-scale'), readerUiScale: $('#reader-ui-scale'),
    readerTextScaleValue: $('#reader-text-scale-value'), readerUiScaleValue: $('#reader-ui-scale-value'),
    diagnosticsOpen: $('#diagnostics-open'), diagnosticsClose: $('#diagnostics-close'),
    settingsDialog: $('#settings-dialog'), settingsOpen: $('#settings-open'), settingsClose: $('#settings-close'),
    postCacheHours: $('#post-cache-hours'), postCacheApply: $('#post-cache-apply'), cacheSettingsStatus: $('#cache-settings-status'),
    postTabs: $('#post-tabs'),
    libraryItems: $('#library-items'), libraryDetail: $('#library-detail'), libraryCount: $('#library-count'), libraryStatus: $('#library-status'),
    librarySearch: $('#library-search'), libraryCollectionFilter: $('#library-collection-filter'), libraryKindFilter: $('#library-kind-filter'),
    libraryExport: $('#library-export'), libraryImport: $('#library-import'),
    saveLinkDetails: $('#save-link-details'), saveLinkUrl: $('#save-link-url'), saveLinkKind: $('#save-link-kind'),
    saveLinkCollection: $('#save-link-collection'), saveLinkForever: $('#save-link-forever'), saveLinkButton: $('#save-link-button'),
    groupSelect: $('#group-select'), groupName: $('#group-name'), groupSubreddits: $('#group-subreddits'),
    groupPostHours: $('#group-post-hours'), groupPostForever: $('#group-post-forever'), groupMediaHours: $('#group-media-hours'),
    groupMediaForever: $('#group-media-forever'), groupSave: $('#group-save'), groupDelete: $('#group-delete'), groupStatus: $('#group-status'),
  };

  const tauri = window.__TAURI__;
  const nativeInvoke = tauri && tauri.core && typeof tauri.core.invoke === 'function'
    ? tauri.core.invoke.bind(tauri.core)
    : null;
  let tabSync = Promise.resolve();
  const discussionWriters = new Set([
    'fetch_listing_page', 'open_link_post', 'fetch_comment_page', 'fetch_thread',
    'fetch_subreddit', 'search_feed', 'search_reddit', 'fetch_search_page',
    'import_json', 'import_fixture', 'save_library_post', 'fetch_comment_listing', 'save_offline_post'
  ]);
  const positionReads = new WeakMap();
  let positionReadSequence = 0;
  let acceptedPositionRead = 0;
  const invoke = nativeInvoke && (async (command, args) => {
    const read = ++positionReadSequence;
    const save = positionSaveSequence;
    const startedDuringSave = pendingPositionSaves > 0;
    // Opening a background tab can start a capture in the same event.
    // Publish tab protection before the capture can evict anything.
    if (discussionWriters.has(command)) await tabSync;
    const result = await nativeInvoke(command, args);
    const incoming = result?.snapshot ?? result;
    if (incoming && Array.isArray(incoming.threads) && Object.hasOwn(incoming, 'position')) {
      positionReads.set(incoming, { read, save, startedDuringSave });
    }
    return result;
  });
  let snapshot = null;
  let redditSearch = null;
  let redditSearchSequence = 0;
  let searchVisitGeneration = 0;
  let searchPageFlight = null;
  let activeRedditSearchOperation = null;
  let libraryState = { groups: [], items: [] };
  let librarySelectedId = null;
  let libraryBusy = false;
  let libraryItemOpenSequence = 0;
  let libraryVisitGeneration = 0;
  let libraryLoaded = false;
  let libraryNeedsRender = false;
  let libraryLoadSequence = 0;
  // A committed restore stays confirmed until a fresh Library view is installed.
  let libraryRestoreRefresh = null; // 'pending' until a failure has been reported, then 'failed'
  let librarySearchSequence = 0;
  let librarySearchTimer = 0;
  let librarySearchHits = [];
  let librarySearchStatus = '';
  let groupEditDirty = false;
  let activeId = null;
  let browseDraftOpen = false;
  let activeSubreddit = 'soccer';
  let pendingAnchor = null;
  let pendingId = null;
  let operationSequence = 0;
  let subredditRequestSequence = 0;
  let pendingCommunityTransition = null;
  let cacheSearchSequence = 0;
  let cacheSearchTimer = 0;
  let cacheSettingsSequence = 0;
  let cacheSettingsEditSequence = 0;
  let cacheSettingsDirty = false;
  let appLinksReady = false;
  let appLinkDrainBusy = false;
  let appLinkDrainRequested = false;
  let toastTimer = 0;
  let keyboardNavigationSequence = 0;
  let lastSavedPosition = null;
  let positionSaveSequence = 0;
  let pendingPositionSaves = 0;
  let explicitAnchorGeneration = 0;
  const restoringReaderFocus = new WeakSet();
  let diagnosticData = null;
  let trustCommandInFlight = false;
  let progressTimer = 0;
  let activeProgress = null;
  let feedbackOwner = null;
  let statusOwner = null;
  let bulkMediaRun = null;
  const mediaSaves = new Map();
  const autoMedia = $('#auto-media');
  const autoMediaScope = $('#auto-media-scope');
  const autoAttempts = new Map();
  let autoMediaPending = false;
  let lastTabShortcut = { action: '', origin: '', at: 0 };
  const mediaByThread = new Map();
  const mediaHintsByThread = new Map();
  const threadDownloadsInFlight = new Map();
  const postLoadsInFlight = new Map();
  const readerMediaStates = new Map();
  const videoStreamCandidates = new Map();
  const streamPlayersByThread = new Map();
  const viewScrollPositions = new Map();
  const collapsedCommentIds = new Set();
  const unreadReplies = new Map();
  const lastChecked = new Map();
  const refreshMinutes = { feed: 10, comment: 5 };
  let checkingFeed = null;
  let scrollView = null;
  const liveArticleRequests = new Map();
  let selectedFlair = '';
  let flairSource = '';
  const cachedThreadOpensInFlight = new Map();
  const playbackEventTimes = new WeakMap();
  const mediaWatchPlayers = new Map();
  const WATCH_REPORT_INTERVAL_MS = 5000;
  const mediaPlayerSession = Date.now().toString(36);
  let mediaPlayerCounter = 0;
  let playbackEventWindowStarted = 0;
  let playbackEventWindowCount = 0;
  const inlineExpanded = new Set();
  let articleVisit = null;
  const linkPreviewRequests = new Set();
  const linkPreviewCompleted = new Set();
  const discussionRefreshStates = new Map();
  const discussionRefreshInFlight = new Map();
  const listingBySubreddit = new Map();
  // Applied source requests describe the rows, not the user's default for a new fetch.
  const listingSpecBySubreddit = new Map();
  const listingPaginationBySubreddit = new Map();
  const listingPageInFlight = new Map();
  let listingPageRequestSequence = 0;
  let listingSentinelObserver = null;
  const threadCache = new Map();
  const loadedThreadIds = new Set();
  const unavailableThreadIds = new Set();

  let legacyPostTabsPreference = false;
  function loadPreferences() {
    const defaults = { tab: 'browse', subredditOrder: 'recent', postSort: 'hot', topPeriod: 'day', mediaPresentation: 'inline', readerTextScale: 100, readerUiScale: 100, theme: 'classified', accent: 'amber', favorites: [], recent: [], lastSubreddit: 'soccer', listings: {}, postTabs: [], activePostId: null };
    try {
      const savedValue = localStorage.getItem(PREFERENCES_KEY);
      const saved = JSON.parse(savedValue || '{}');
      legacyPostTabsPreference = !Object.prototype.hasOwnProperty.call(saved, 'postTabs');
      return {
        ...defaults,
        ...saved,
        postTabsLayout: saved.postTabsLayout === 'vertical' ? 'vertical' : 'horizontal',
        subredditTabsLayout: saved.subredditTabsLayout === 'horizontal' ? 'horizontal' : 'vertical',
        tab: ['browse', 'reader', 'library'].includes(saved.tab) ? saved.tab : 'browse',
        subredditOrder: ['recent', 'favorites', 'alphabetical'].includes(saved.subredditOrder) ? saved.subredditOrder : defaults.subredditOrder,
        postSort: ['hot', 'new', 'top', 'rising'].includes(saved.postSort) ? saved.postSort : defaults.postSort,
        topPeriod: ['hour', 'day', 'week', 'month', 'year', 'all'].includes(saved.topPeriod) ? saved.topPeriod : defaults.topPeriod,
        mediaPresentation: saved.mediaPresentation === 'collapsed' ? 'collapsed' : 'inline',
        readerTextScale: Number.isInteger(saved.readerTextScale) && saved.readerTextScale >= 85 && saved.readerTextScale <= 140 ? saved.readerTextScale : defaults.readerTextScale,
        readerUiScale: Number.isInteger(saved.readerUiScale) && saved.readerUiScale >= 85 && saved.readerUiScale <= 125 ? saved.readerUiScale : defaults.readerUiScale,
        theme: ['system', 'classified', 'classified_light'].includes(saved.theme) ? saved.theme : defaults.theme,
        accent: ['blue', 'red', 'amber', 'teal'].includes(saved.accent) ? saved.accent : defaults.accent,
        lastSubreddit: /^[a-z0-9_]{2,21}$/.test(saved.lastSubreddit || '') ? saved.lastSubreddit : defaults.lastSubreddit,
        favorites: Array.isArray(saved.favorites) ? saved.favorites.filter((name) => /^[a-z0-9_]{2,21}$/.test(name)) : [],
        recent: Array.isArray(saved.recent) ? saved.recent.filter((name) => /^[a-z0-9_]{2,21}$/.test(name)).slice(0, 30) : [],
        listings: saved.listings && typeof saved.listings === 'object' ? Object.fromEntries(Object.entries(saved.listings).filter(([name, ids]) => /^[a-z0-9_]{2,21}$/.test(name) && Array.isArray(ids)).slice(0, 30).map(([name, ids]) => [name, ids.filter((id) => /^t3_[A-Za-z0-9_]+$/.test(id)).slice(0, 2000)])) : {},
        postTabs: Array.isArray(saved.postTabs) ? saved.postTabs.filter((tab) => tab && /^t3_[A-Za-z0-9_]+$/.test(tab.id)).map((tab) => ({ id: tab.id, anchor: typeof tab.anchor === 'string' ? tab.anchor.slice(0, 100) : tab.id, cachedOnly: tab.cachedOnly === true })) : [],
        activePostId: typeof saved.activePostId === 'string' && /^t3_[A-Za-z0-9_]+$/.test(saved.activePostId) ? saved.activePostId : null,
      };
    } catch (_) { return defaults; }
  }
  const preferences = loadPreferences();
  activeSubreddit = preferences.lastSubreddit;
  ui.input.value = `/r/${activeSubreddit}`;
  ui.subredditOrder.value = preferences.subredditOrder;
  ui.postSort.value = preferences.postSort;
  ui.topPeriod.value = preferences.topPeriod;
  ui.mediaPresentation.value = preferences.mediaPresentation;
  ui.readerTextScale.value = String(preferences.readerTextScale);
  ui.readerUiScale.value = String(preferences.readerUiScale);
  ui.readerTextScaleValue.value = `${preferences.readerTextScale}%`;
  ui.readerUiScaleValue.value = `${preferences.readerUiScale}%`;
  ui.theme.value = preferences.theme;
  ui.accent.value = preferences.accent;

  function applyAppearance() {
    const postLayout = preferences.postTabsLayout || 'horizontal';
    const communityLayout = preferences.subredditTabsLayout || 'vertical';
    document.documentElement.dataset.postTabs = postLayout;
    document.documentElement.dataset.subredditTabs = communityLayout;
    $('#post-tabs-layout').value = postLayout;
    $('#subreddit-tabs-layout').value = communityLayout;
    $('.reader-tabs').setAttribute('aria-orientation', postLayout);
    const communityTools = $('.subreddit-tools');
    if (communityTools) communityTools.open = communityLayout !== 'horizontal';
    document.documentElement.dataset.theme = preferences.theme;
    document.documentElement.dataset.accent = preferences.accent;
    document.documentElement.style.colorScheme = preferences.theme === 'system' ? 'light dark' : (preferences.theme === 'classified' ? 'dark' : 'light');
    document.documentElement.style.setProperty('--reader-text-scale', String(preferences.readerTextScale / 100));
    document.documentElement.style.setProperty('--reader-ui-scale', String(preferences.readerUiScale / 100));
  }
  applyAppearance();

  function savePreferences() {
    try { localStorage.setItem(PREFERENCES_KEY, JSON.stringify(preferences)); }
    catch (_) { toast('Preferences could not be saved in this webview.'); }
  }

  function setStatus(text, kind = '', owner = null) {
    statusOwner = owner;
    ui.connection.textContent = text;
    ui.connection.title = text;
    ui.dot.className = `status-dot${kind ? ` ${kind}` : ''}`;
  }

  function setFeedback(text = '', error = false, retry = null, action = null, owner = null) {
    feedbackOwner = owner;
    ui.feedback.replaceChildren();
    ui.feedback.hidden = !text;
    ui.feedback.classList.toggle('error', error);
    if (!text) return;
    ui.feedback.append(document.createTextNode(text));
    if (retry) {
      const button = element('button', 'button secondary retry-action', 'Retry');
      button.type = 'button';
      button.dataset.testid = 'retry-action';
      button.addEventListener('click', retry);
      ui.feedback.append(button);
    }
    if (action) {
      const button = element('button', 'button secondary feedback-action', action.label);
      button.type = 'button';
      button.addEventListener('click', action.onClick);
      ui.feedback.append(button);
    }
  }

  function setCacheSearchPanel(open) {
    ui.cacheSearchResults.hidden = !open;
    ui.cacheSearch.setAttribute('aria-expanded', String(open));
  }

  function resetCacheSearchPopover({ hide = true } = {}) {
    ui.cacheSearchResults.classList.remove('exact-community');
    $('#community-matches').replaceChildren();
    $('#community-matches').hidden = true;
    ui.cacheSearchList.replaceChildren();
    ui.cacheSearchList.setAttribute('aria-busy', 'false');
    ui.cacheSearchStatus.textContent = '';
    ui.cacheSearchStatus.hidden = true;
    ui.cacheSearchStatus.classList.remove('error');
    ui.cacheSearchRetry.hidden = true;
    ui.cacheSearchRetry.disabled = false;
    if (hide) setCacheSearchPanel(false);
  }

  function toast(message) {
    ui.toast.textContent = message;
    ui.toast.hidden = false;
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => { ui.toast.hidden = true; }, 2800);
  }

  function explainError(error) {
    if (typeof error === 'string') return error;
    if (error && typeof error.message === 'string') return error.message;
    try { return JSON.stringify(error); } catch (_) { return String(error); }
  }

  function formatDate(timestamp) {
    const date = new Date(Number(timestamp) * 1000);
    if (!Number.isFinite(date.getTime())) return 'time unavailable';
    return date.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  }

  function formatBytes(value) {
    const bytes = Number(value);
    if (!Number.isFinite(bytes) || bytes < 0) return '—';
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
    return `${(bytes / 1024 / 1024).toFixed(2)} MiB`;
  }

  function setReaderMessage(message, error = false) {
    ui.view.hidden = true;
    syncReadingIndex();
    ui.state.hidden = false;
    ui.state.classList.toggle('error', error);
    ui.state.textContent = message;
  }

  function element(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function diagnosticsReport(diagnostics = diagnosticData) {
    return diagnostics && diagnostics.report && typeof diagnostics.report === 'object' ? diagnostics.report : diagnostics;
  }

  function sourceTrustRecovery(report = diagnosticsReport()) {
    const source = report && report.source && typeof report.source === 'object' ? report.source : null;
    return source && source.trust_recovery && typeof source.trust_recovery === 'object' ? source.trust_recovery : null;
  }

  function updateTrustRecovery(report = diagnosticsReport()) {
    if (!ui.trustRecoveryPanel) return;
    const macOS = report && report.platform && report.platform.os === 'macos';
    const trust = sourceTrustRecovery(report);
    const available = Boolean(invoke && macOS && trust && trust.available === true);
    ui.trustRecoveryPanel.hidden = !available;
    if (!available) return;

    const proxy = report.proxy && typeof report.proxy === 'object' ? report.proxy : {};
    const failed = Number(proxy.tls_failed) || 0;
    const ok = Number(proxy.tls_ok) || 0;
    const state = trust.state;
    if (state === 'installing' || trustCommandInFlight) {
      ui.trustRecoveryButton.disabled = true;
      ui.trustRecoveryButton.textContent = 'Waiting for macOS confirmation…';
      ui.trustRecoveryStatus.textContent = 'Confirm the request in the macOS system dialog to continue.';
    } else {
      ui.trustRecoveryButton.disabled = false;
      ui.trustRecoveryButton.textContent = 'Allow proxy certificate…';
      if (state === 'installed') {
        ui.trustRecoveryStatus.textContent = 'Certificate added. Fetch posts again to reconnect.';
      } else if (state === 'failed') {
        ui.trustRecoveryStatus.textContent = 'Certificate setup did not finish. You can try again.';
      } else if (failed > 0 && ok === 0) {
        ui.trustRecoveryStatus.textContent = `No successful Reddit TLS connection is recorded (${failed} failed). Allow the certificate, then fetch posts again.`;
      } else {
        ui.trustRecoveryStatus.textContent = 'Available if Reddit source TLS is failing.';
      }
    }
  }

  function sourceTrustFailureHint() {
    const report = diagnosticsReport();
    if (!invoke || !report || !report.platform || report.platform.os !== 'macos') return '';
    const proxy = report.proxy && typeof report.proxy === 'object' ? report.proxy : {};
    const failed = Number(proxy.tls_failed) || 0;
    const ok = Number(proxy.tls_ok) || 0;
    if (failed <= 0 || ok !== 0) return '';
    const trust = sourceTrustRecovery(report);
    return trust && trust.available === true
      ? ' macOS reports failed Reddit TLS connections; open Diagnostics to review the certificate option, then fetch posts again.'
      : ' macOS reports failed Reddit TLS connections; open Diagnostics to review certificate status.';
  }

  function refreshDiagnostics(data, authoritative = false) {
    const incoming = data && typeof data === 'object'
      ? (authoritative ? data : (data.diagnostics && typeof data.diagnostics === 'object' ? data.diagnostics : data))
      : null;
    if (incoming && (authoritative || !diagnosticData)) diagnosticData = incoming;
    const diagnostics = diagnosticData;
    ui.diagnostics.replaceChildren();
    if (diagnostics && typeof diagnostics === 'object') {
      for (const [key, value] of Object.entries(diagnostics)) {
        const row = element('div');
        const display = value === null || value === undefined ? '—' : typeof value === 'object' ? JSON.stringify(value) : String(value);
        row.append(element('dt', '', key.replaceAll('_', ' ')), element('dd', '', display));
        ui.diagnostics.append(row);
      }
      ui.detail.textContent = JSON.stringify(diagnostics, null, 2);
      renderPerformanceSummary(diagnostics);
      const report = diagnosticsReport(diagnostics);
      updateTrustRecovery(report);
      const platform = report && report.platform;
      const platformLabel = platform && typeof platform === 'object'
        ? [platform.os, platform.arch].filter((value) => typeof value === 'string' && value).join(' ')
        : (typeof platform === 'string' ? platform : '');
      const summary = [diagnostics.version ?? (report && report.version), platformLabel].filter((value) => value !== undefined && value !== null && value !== '').join(' · ');
      ui.mode.textContent = summary;
    } else {
      updateTrustRecovery(null);
      ui.detail.textContent = 'No diagnostics are available.';
      renderPerformanceSummary(null);
      ui.mode.textContent = '';
    }
  }

  function formatElapsed(milliseconds) {
    const seconds = Math.max(0, Number(milliseconds) || 0) / 1000;
    return seconds < 10 ? `${seconds.toFixed(1)} s` : `${Math.round(seconds)} s`;
  }

  function renderPerformanceSummary(diagnostics) {
    if (!ui.performanceSummary) return;
    const report = diagnostics && diagnostics.report && typeof diagnostics.report === 'object' ? diagnostics.report : diagnostics;
    const rows = report && Array.isArray(report.operations) ? report.operations
      .filter((item) => item && typeof item === 'object').slice(-6).reverse() : [];
    ui.performanceSummary.replaceChildren();
    if (!rows.length) {
      ui.performanceSummary.append(element('li', 'muted', 'No recent operations.'));
      return;
    }
    for (const item of rows) {
      const stage = item.stage === 'source' ? 'Subreddit fetch' : item.stage === 'post' ? 'Post and media' : (['source_fetch', 'post_fetch', 'inline_media', 'playback_loadedmetadata', 'playback_playing', 'playback_waiting', 'playback_stalled', 'playback_error', 'playback_seeked'].includes(item.name) ? item.name.replaceAll('_', ' ') : 'Operation');
      const status = item.status === 'failed' ? 'failed' : item.status === 'running' ? 'running' : 'complete';
      const duration = item.elapsed_ms ?? item.duration_ms;
      const count = Number.isFinite(Number(item.count)) ? ` · ${Number(item.count)} items` : '';
      const time = Number.isFinite(Number(duration)) ? ` · ${formatElapsed(duration)}` : '';
      ui.performanceSummary.append(element('li', `performance-${status}`, `${stage} · ${status}${time}${count}`));
    }
  }

  function recordClientEvent(operation, durationMs, count) {
    if (!invoke || !['source_fetch', 'post_fetch', 'inline_media', 'reader_render'].includes(operation)) return;
    const event = {
      name: operation,
      duration_ms: Math.max(0, Math.min(600000, Math.round(Number(durationMs) || 0))),
      count: Math.max(0, Math.min(10000, Math.round(Number(count) || 0))),
      theme: preferences.theme,
      accent: preferences.accent,
    };
    void invoke('record_client_event', { event }).catch(() => {});
  }

  function recordPlaybackEvent(name, player) {
    const allowed = ['playback_loadedmetadata', 'playback_playing', 'playback_waiting', 'playback_stalled', 'playback_error', 'playback_seeked'];
    if (!invoke || !allowed.includes(name)) return;
    const now = performance.now();
    if (now - playbackEventWindowStarted >= 60000) {
      playbackEventWindowStarted = now;
      playbackEventWindowCount = 0;
    }
    if (playbackEventWindowCount >= 30) return;
    const recent = playbackEventTimes.get(player) || new Map();
    if (now - (recent.get(name) || -Infinity) < 5000) return;
    recent.set(name, now);
    playbackEventTimes.set(player, recent);
    playbackEventWindowCount++;
    const event = {
      name,
      current_time: Number.isFinite(player.currentTime) ? Math.min(86400, Math.max(0, player.currentTime)) : undefined,
      duration: Number.isFinite(player.duration) ? Math.min(86400, Math.max(0, player.duration)) : undefined,
      ready_state: Math.max(0, Math.min(4, Number(player.readyState) || 0)),
      network_state: Math.max(0, Math.min(3, Number(player.networkState) || 0)),
      code: player.error ? Math.max(0, Math.min(4, Number(player.error.code) || 0)) : undefined,
      state: name.slice('playback_'.length),
      theme: preferences.theme,
      accent: preferences.accent,
    };
    for (const key of Object.keys(event)) if (event[key] === undefined) delete event[key];
    void invoke('record_client_event', { event }).catch(() => {});
  }

  function installPlaybackTelemetry(player) {
    for (const name of ['loadedmetadata', 'playing', 'waiting', 'stalled', 'error', 'seeked']) {
      player.addEventListener(name, () => recordPlaybackEvent(`playback_${name}`, player));
    }
  }

  function validWatchDuration(value) {
    return Number.isFinite(value) && value > 0 && value <= 86400;
  }

  function playedRanges(player, duration = Number(player.duration)) {
    if (!validWatchDuration(duration)) return [];
    const ranges = [];
    const played = player.played;
    const count = Math.min(Number(played && played.length) || 0, 128);
    for (let index = 0; index < count; index++) {
      let start;
      let end;
      try {
        start = Number(played.start(index));
        end = Number(played.end(index));
      } catch (_) { continue; }
      start = Math.max(0, Math.min(duration, start));
      end = Math.max(0, Math.min(duration, end));
      if (Number.isFinite(start) && Number.isFinite(end) && end > start) ranges.push([start, end]);
    }
    return ranges;
  }

  function sendMediaWatch(player, state, active) {
    if (!invoke || !state) return;
    const duration = Number(player.duration);
    if (Number.isFinite(duration) && duration > 86400) return;
    if (validWatchDuration(duration)) state.lastValidDuration = duration;
    const safeDuration = validWatchDuration(duration) ? duration : state.lastValidDuration;
    if (!validWatchDuration(safeDuration)) return;
    const payload = {
      player_id: state.playerId,
      thread_id: state.threadId,
      file_name: state.fileName,
      duration: safeDuration,
      played_ranges: playedRanges(player, safeDuration),
      active: Boolean(active),
    };
    state.pending = state.pending.catch(() => {}).then(() => invoke('record_media_watch', payload)).catch(() => {});
  }

  function releaseMediaWatchesWithin(container) {
    if (!container || typeof container.querySelectorAll !== 'function') return;
    for (const [id, stream] of streamPlayersByThread) {
      if (container.contains(stream.player)) {
        stopStreamPlayer(stream);
        streamPlayersByThread.delete(id);
      }
    }
    for (const player of container.querySelectorAll('video, audio')) {
      const state = mediaWatchPlayers.get(player);
      if (!state) continue;
      state.actuallyPlaying = false;
      if (state.leaseTimer !== null) window.clearInterval(state.leaseTimer);
      state.leaseTimer = null;
      try { player.pause(); } catch (_) { /* detached player */ }
      sendMediaWatch(player, state, false);
      mediaWatchPlayers.delete(player);
    }
  }

  function installMediaWatchTracking(player, threadId, fileName) {
    mediaPlayerCounter += 1;
    const playerId = `player-${mediaPlayerSession}-${mediaPlayerCounter.toString(36)}`;
    const state = { playerId, threadId, fileName, actuallyPlaying: false, lastReportedAt: 0, lastValidDuration: 0, leaseTimer: null, pending: Promise.resolve() };
    mediaWatchPlayers.set(player, state);
    const stop = () => {
      state.actuallyPlaying = false;
      if (state.leaseTimer !== null) window.clearInterval(state.leaseTimer);
      state.leaseTimer = null;
      sendMediaWatch(player, state, false);
    };
    const renew = () => {
      if (!state.actuallyPlaying || player.paused || player.ended || !validWatchDuration(Number(player.duration))) {
        stop();
        return;
      }
      state.lastReportedAt = performance.now();
      sendMediaWatch(player, state, true);
    };
    player.addEventListener('playing', () => {
      if (player.paused || player.ended || player.seeking || !validWatchDuration(Number(player.duration))) return;
      state.actuallyPlaying = true;
      state.lastReportedAt = performance.now();
      sendMediaWatch(player, state, true);
      if (state.leaseTimer === null) {
        state.leaseTimer = window.setInterval(renew, WATCH_REPORT_INTERVAL_MS);
      }
    });
    player.addEventListener('timeupdate', () => {
      if (!state.actuallyPlaying || player.paused || player.ended || player.seeking) return;
      const now = performance.now();
      if (now - state.lastReportedAt < WATCH_REPORT_INTERVAL_MS) return;
      renew();
    });
    for (const name of ['pause', 'ended', 'emptied', 'error']) {
      player.addEventListener(name, stop);
    }
  }

  function releaseAllMediaWatches() {
    for (const [player, state] of mediaWatchPlayers) {
      state.actuallyPlaying = false;
      if (state.leaseTimer !== null) window.clearInterval(state.leaseTimer);
      state.leaseTimer = null;
      sendMediaWatch(player, state, false);
    }
  }

  function invalidateThreadMedia(id) {
    mediaByThread.delete(id);
    autoAttempts.delete(id);
  }

  function retryMediaControl(id, failure) {
    const retry = element('button', 'button secondary media-retry', 'Retry post and media download');
    retry.type = 'button';
    retry.addEventListener('click', (event) => {
      event.stopPropagation();
      invalidateThreadMedia(id);
      void selectThread(id, id, true);
    });
    failure.append(retry);
  }

  const progressStagePriority = new Map([
    ['media_download', 0], ['media_queue', 1], ['source_teardown', 2], ['parse', 3],
    ['source_startup', 4], ['cache_commit', 5], ['post_source_queue', 6],
    ['listing_queue', 7], ['source', 8], ['post', 9],
  ]);

  function progressStageLabel(stage, message) {
    const listing = /subreddit/i.test(message);
    const labels = {
      listing_queue: 'Queueing subreddit listing',
      post_source_queue: 'Queueing post source',
      source_startup: 'Starting source request',
      source: listing ? 'Fetching subreddit source' : 'Fetching post source',
      parse: 'Parsing source response',
      cache_commit: 'Saving to cache',
      source_teardown: 'Closing source request',
      media_queue: 'Queueing media download',
      media_download: 'Downloading media',
      post: listing ? 'Loading subreddit posts' : 'Fetching post and media',
    };
    return labels[stage] || 'Working';
  }

  function startOperationProgress(message, transition, community = null) {
    stopOperationProgress();
    const startedAt = performance.now();
    const active = { message, transition, startedAt, polling: false, community };
    activeProgress = active;
    const ownsProgress = () => activeProgress === active && transition === operationSequence
      && (!community || communityOwnsView(community));
    progressTimer = window.setInterval(async () => {
      if (!ownsProgress()) {
        stopOperationProgress(transition);
        return;
      }
      const elapsed = performance.now() - active.startedAt;
      if (elapsed < 700 || active.polling) return;
      active.polling = true;
      let stage = 'Working';
      let stageElapsed = elapsed;
      try {
        const diagnostics = await invoke('app_diagnostics');
        const report = diagnostics && diagnostics.report && typeof diagnostics.report === 'object' ? diagnostics.report : diagnostics;
        const operations = report && Array.isArray(report.active_operations)
          ? report.active_operations.filter((item) => item && typeof item === 'object') : [];
        operations.sort((a, b) => {
          const priority = (progressStagePriority.get(a.stage) ?? 100) - (progressStagePriority.get(b.stage) ?? 100);
          return priority || (Number(b.started_at_ms) || 0) - (Number(a.started_at_ms) || 0);
        });
        const running = operations[0];
        if (running) stage = progressStageLabel(running.stage, active.message);
        if (running && Number.isFinite(Number(running.elapsed_ms))) stageElapsed = Number(running.elapsed_ms);
      } catch (_) { /* Keep a useful elapsed-time fallback if diagnostics are unavailable. */ }
      if (!ownsProgress()) {
        stopOperationProgress(transition);
        return;
      }
      // A newer notice can replace either channel without starting an operation.
      if (!community || feedbackOwner === community) {
        feedbackOwner = community;
        ui.feedback.textContent = `${stage} · ${formatElapsed(stageElapsed)}`;
      }
      if (!community || statusOwner === community) setStatus(`${active.message} · ${formatElapsed(stageElapsed)}`, '', community);
      active.polling = false;
    }, 800);
  }

  function stopOperationProgress(transition = null) {
    if (transition !== null && activeProgress?.transition !== transition) return;
    const community = activeProgress?.community;
    if (progressTimer) window.clearInterval(progressTimer);
    progressTimer = 0;
    activeProgress = null;
    if (community && feedbackOwner === community) setFeedback('');
    if (community && statusOwner === community) setStatus('Ready', 'ready');
  }

  async function refreshAppDiagnostics() {
    if (!invoke) {
      ui.diagnosticsStatus.textContent = 'Launch the native app to read application diagnostics.';
      return;
    }
    ui.diagnosticsRefresh.disabled = true;
    ui.diagnosticsStatus.textContent = 'Refreshing diagnostics…';
    try {
      const result = await invoke('app_diagnostics');
      if (!result || typeof result !== 'object' || Array.isArray(result)) throw new Error('Native command returned invalid diagnostics.');
      refreshDiagnostics(result, true);
      ui.diagnosticsStatus.textContent = 'Diagnostics refreshed.';
    } catch (error) {
      ui.diagnosticsStatus.textContent = `Could not refresh diagnostics: ${explainError(error)}`;
    } finally {
      ui.diagnosticsRefresh.disabled = false;
    }
  }

  function diagnosticsJson() {
    return diagnosticData ? JSON.stringify(diagnosticData, null, 2) : '';
  }

  async function copyDiagnostics() {
    const json = diagnosticsJson();
    if (!json) { toast('No diagnostics are available to copy.'); return; }
    try {
      if (!navigator.clipboard || typeof navigator.clipboard.writeText !== 'function') throw new Error('Clipboard API unavailable');
      await navigator.clipboard.writeText(json);
      toast('Diagnostics copied.');
      return;
    } catch (_) { /* Try the local webview copy fallback. */ }

    let copied = false;
    const textarea = element('textarea');
    textarea.value = json;
    textarea.setAttribute('readonly', '');
    textarea.style.position = 'fixed';
    textarea.style.left = '-10000px';
    textarea.style.top = '0';
    document.body.append(textarea);
    textarea.focus();
    textarea.select();
    try { copied = document.execCommand('copy'); } catch (_) { /* Use manual selection below. */ }
    textarea.remove();
    if (copied) {
      toast('Diagnostics copied.');
    } else {
      const selection = window.getSelection();
      const range = document.createRange();
      range.selectNodeContents(ui.detail);
      if (selection) { selection.removeAllRanges(); selection.addRange(range); }
      ui.diagnosticsStatus.textContent = 'Clipboard access is unavailable. The JSON is selected; copy it manually.';
    }
  }

  function exportDiagnostics() {
    const json = diagnosticsJson();
    if (!json) { toast('No diagnostics are available to export.'); return; }
    let url;
    const link = element('a');
    link.download = 'offline-reader-diagnostics.json';
    link.style.position = 'fixed';
    link.style.left = '-10000px';
    try {
      url = URL.createObjectURL(new Blob([json], { type: 'application/json' }));
      link.href = url;
      document.body.append(link);
      link.click();
    } catch (error) {
      if (url) URL.revokeObjectURL(url);
      toast(`Could not export diagnostics: ${explainError(error)}`);
      return;
    } finally {
      link.remove();
    }
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    toast('Diagnostics exported.');
  }

  async function exportSupportBundle() {
    if (!invoke) {
      ui.diagnosticsStatus.textContent = 'Launch the native app to export a support ZIP.';
      return;
    }
    ui.supportExport.disabled = true;
    ui.supportExport.setAttribute('aria-busy', 'true');
    ui.supportExport.textContent = 'Preparing support ZIP…';
    ui.diagnosticsStatus.textContent = 'Preparing support ZIP…';
    try {
      const result = await invoke('export_support_bundle');
      if (result === null) {
        ui.diagnosticsStatus.textContent = 'Support ZIP export canceled.';
        return;
      }
      if (!result || typeof result.path !== 'string' || !result.path || !Number.isFinite(Number(result.bytes))) {
        throw new Error('Native command returned an invalid support export result.');
      }
      const events = Array.isArray(result.events) ? result.events.length : Number(result.events);
      const eventSummary = Number.isFinite(events) ? ` · ${events} events` : '';
      ui.diagnosticsStatus.textContent = `Support ZIP saved to ${result.path} · ${formatBytes(result.bytes)}${eventSummary}`;
      toast('Support ZIP exported.');
    } catch (error) {
      ui.diagnosticsStatus.textContent = `Could not export support ZIP: ${explainError(error)}`;
    } finally {
      ui.supportExport.disabled = false;
      ui.supportExport.removeAttribute('aria-busy');
      ui.supportExport.textContent = 'Export support ZIP…';
    }
  }

  async function allowProxyCertificate() {
    const report = diagnosticsReport();
    const trust = sourceTrustRecovery(report);
    if (!invoke || trustCommandInFlight || !report || !report.platform || report.platform.os !== 'macos' ||
        !trust || trust.available !== true || ui.trustRecoveryButton.disabled) return;

    let feedback = '';
    trustCommandInFlight = true;
    ui.trustRecoveryButton.disabled = true;
    ui.trustRecoveryButton.textContent = 'Waiting for macOS confirmation…';
    ui.trustRecoveryStatus.textContent = 'Waiting for the native confirmation dialog…';
    ui.diagnosticsStatus.textContent = 'Waiting for macOS confirmation. No certificate is added unless you confirm in the system dialog.';
    try {
      const result = await invoke('trust_source_certificate');
      if (result === null) {
        feedback = 'No certificate was added. You can choose again if you want to continue.';
      } else if (result && result.state === 'installed' && result.host === 'www.reddit.com') {
        feedback = 'Certificate added for www.reddit.com. Fetch posts again to reconnect.';
      } else {
        throw new Error('Native command returned an unexpected certificate result.');
      }
    } catch (error) {
      feedback = `Could not add the proxy certificate: ${explainError(error)}`;
    } finally {
      try {
        const latest = await invoke('app_diagnostics');
        if (latest && typeof latest === 'object' && !Array.isArray(latest)) refreshDiagnostics(latest, true);
      } catch (_) { /* Keep the action result visible if the follow-up diagnostics refresh fails. */ }
      trustCommandInFlight = false;
      updateTrustRecovery(diagnosticsReport());
      if (feedback) {
        ui.trustRecoveryStatus.textContent = feedback;
        ui.diagnosticsStatus.textContent = feedback;
      }
    }
  }

  function setTab(tab, persist = true) {
    const active = ['browse', 'reader', 'library'].includes(tab) ? tab : 'browse';
    if (active !== 'reader' && document.body.classList.contains('focus-reading')) setReadingFocus(false);
    const nextView = active === 'browse' ? `browse:${redditSearch ? `search:${redditSearch.cached ? 'cache' : redditSearch.subreddit || 'all'}:${redditSearch.query}` : activeSubreddit}` : active === 'reader' ? `reader:${activeId}` : active;
    const changed = scrollView !== nextView;
    if (changed) {
      searchVisitGeneration++;
      if (scrollView === 'library') {
        libraryVisitGeneration++;
        if (ui.libraryStatus.textContent === LIBRARY_OPENING) ui.libraryStatus.textContent = libraryItemCountStatus();
      }
      if (pendingCommunityTransition) stopOperationProgress(pendingCommunityTransition.transition);
      retireSearchPageFlight();
      if (activeRedditSearchOperation?.restartVisit !== undefined) cancelRedditSearch();
    }
    if (changed && scrollView) viewScrollPositions.set(scrollView, window.scrollY);
    ui.browsePanel.hidden = active !== 'browse';
    ui.readerPanel.hidden = active !== 'reader';
    if (active !== 'reader') ui.readerPanel.classList.remove('index-open');
    ui.libraryPanel.hidden = active !== 'library';
    if (active === 'library' && libraryNeedsRender) {
      renderLibrary();
      renderGroupEditor();
      libraryNeedsRender = false;
    }
    for (const button of ui.tabs) {
      const selected = button.dataset.tab === active;
      if (button.id === 'tab-library') button.setAttribute('aria-pressed', String(selected));
      else {
        button.setAttribute('aria-selected', String(selected));
        button.tabIndex = selected ? 0 : -1;
      }
    }
    if (persist) { preferences.tab = active; savePreferences(); }
    scrollView = nextView;
    renderPostTabs();
    if (changed) window.scrollTo(0, viewScrollPositions.get(nextView) || 0);
    if (active === 'library' && invoke && !libraryLoaded) void loadLibraryState();
    if (active === 'browse' && !redditSearch) {
      const state = listingPaginationBySubreddit.get(activeSubreddit);
      if (state?.unrenderedIds?.size) {
        const pendingIds = state.unrenderedIds;
        state.unrenderedIds = new Set();
        renderList({ appendOnly: true, appendedIds: pendingIds });
      }
    }
    updateListingPagination();
  }

  function renderSubreddits() {
    const favorites = new Set(preferences.favorites);
    const groupNames = [...new Set(libraryState.groups.flatMap((group) => group.subreddits || []))];
    const selectedGroup = ui.subredditGroupFilter.value;
    ui.subredditGroupFilter.replaceChildren(new Option('All subreddits', ''));
    for (const group of libraryState.groups) ui.subredditGroupFilter.append(new Option(group.name, group.id));
    ui.subredditGroupFilter.value = libraryState.groups.some((group) => group.id === selectedGroup) ? selectedGroup : '';
    const names = [...new Set(preferences.recent.concat(preferences.favorites, groupNames))];
    const group = libraryState.groups.find((item) => item.id === ui.subredditGroupFilter.value);
    let ordered = group ? [...group.subreddits] : names;
    if (preferences.subredditOrder === 'favorites') ordered = ordered.filter((name) => favorites.has(name));
    else if (preferences.subredditOrder === 'alphabetical') ordered = [...ordered].sort((a, b) => a.localeCompare(b));
    ui.subreddits.replaceChildren();
    ui.subredditEmpty.hidden = ordered.length > 0;
    ui.subredditEmpty.textContent = ui.subredditGroupFilter.value ? 'No subreddits in this group.' : (preferences.subredditOrder === 'favorites' ? 'Favorite a subreddit to see it here.' : 'Fetched subreddits will appear here.');
    for (const name of ordered) {
      const row = element('div', 'subreddit-row');
      const visit = element('button', 'subreddit-visit', `r/${name}`);
      visit.dataset.subreddit = name;
      visit.type = 'button';
      if (name === activeSubreddit) visit.setAttribute('aria-current', 'page');
      visit.addEventListener('click', () => void browseSubreddit(`/r/${name}`));
      const favorite = element('button', 'subreddit-star', favorites.has(name) ? '★' : '☆');
      favorite.type = 'button';
      favorite.setAttribute('aria-label', favorites.has(name) ? `Remove r/${name} from favorites` : `Favorite r/${name}`);
      favorite.setAttribute('aria-pressed', String(favorites.has(name)));
      favorite.addEventListener('click', () => toggleFavorite(name));
      row.append(visit, favorite);
      ui.subreddits.append(row);
    }
    const current = (() => { try { return normalizeSubreddit(ui.input.value); } catch (_) { return ''; } })();
    ui.favoriteCurrent.disabled = !current;
    const isCurrentFavorite = favorites.has(current);
    ui.favoriteCurrent.textContent = isCurrentFavorite ? '★ Favorited' : '☆ Favorite';
    const favoriteLabel = current ? `${isCurrentFavorite ? 'Remove' : 'Add'} r/${current} ${isCurrentFavorite ? 'from' : 'to'} favorites` : 'Favorite current subreddit';
    ui.favoriteCurrent.setAttribute('aria-label', favoriteLabel);
    ui.favoriteCurrent.title = favoriteLabel;
    ui.favoriteCurrent.setAttribute('aria-pressed', String(isCurrentFavorite));
  }

  function normalizeLibraryState(state) {
    if (!state || !Array.isArray(state.groups) || !Array.isArray(state.items)) throw new Error('Native library returned an invalid result.');
    return {
      groups: state.groups.filter((group) => group && typeof group.id === 'string' && typeof group.name === 'string' && Array.isArray(group.subreddits)),
      items: state.items.filter((item) => item && typeof item.id === 'string' && ['post', 'article', 'video', 'image', 'audio'].includes(item.kind) && item.thread && typeof item.thread === 'object' && Array.isArray(item.media)),
    };
  }

  function acceptLibraryState(state) {
    libraryState = normalizeLibraryState(state);
    libraryLoaded = true;
    for (const [id, save] of mediaSaves) {
      if (save.itemId && !libraryState.items.some(item => item.id === save.itemId)) {
        mediaSaves.delete(id);
        syncMediaButtons(id);
      }
    }
    for (const item of libraryState.items) {
      if (item.kind !== 'post') {
        mediaByThread.set(item.id, item.media);
      }
    }
    renderSubreddits();
    libraryNeedsRender = ui.libraryPanel.hidden;
    if (!libraryNeedsRender) {
      renderLibrary();
      renderGroupEditor();
    }
    const savedIds = new Set(libraryState.items.filter(item => item.kind === 'post').map(item => item.id));
    for (const card of ui.list.querySelectorAll('.thread-item')) {
      const saved = card.querySelector('.feed-saved');
      if (!savedIds.has(card.dataset.threadId)) saved?.remove();
      else if (!saved) card.querySelector('.thread-meta')?.append(element('span', 'feed-saved', 'Saved'));
    }
    if (ui.librarySearch.value.trim()) scheduleLibrarySearch(0);
  }

  function libraryItemCountStatus() {
    return `${libraryState.items.length} saved ${libraryState.items.length === 1 ? 'item' : 'items'}.`;
  }

  function acceptLibraryRefresh(state) {
    const confirmRestore = libraryRestoreRefresh === 'pending';
    acceptLibraryState(state);
    libraryRestoreRefresh = null;
    ui.libraryStatus.textContent = confirmRestore ? 'Library bundle imported.' : libraryItemCountStatus();
  }

  function acceptLibraryMutation(state, success = '') {
    acceptLibraryState(state);
    // The full mutation view supersedes outstanding reads, including a restore fallback.
    ++libraryLoadSequence;
    if (libraryRestoreRefresh) {
      libraryRestoreRefresh = null;
      ui.libraryStatus.textContent = success ? `Library bundle imported. ${success}` : 'Library bundle imported.';
    } else if (success || ui.libraryStatus.textContent === LIBRARY_LOADING) {
      ui.libraryStatus.textContent = success || libraryItemCountStatus();
    }
  }

  function reportLibraryRefreshError(error) {
    if (libraryRestoreRefresh) {
      libraryRestoreRefresh = 'failed';
      libraryLoaded = false;
      ui.libraryStatus.textContent = `Library bundle imported, but the library view could not be refreshed. ${explainError(error)} Reopen the Library to try again.`;
    } else {
      ui.libraryStatus.textContent = `Could not load the saved library. ${explainError(error)}`;
    }
  }

  async function loadLibraryState({ quiet = false } = {}) {
    const request = ++libraryLoadSequence;
    if (!quiet) ui.libraryStatus.textContent = libraryRestoreRefresh ? LIBRARY_RESTORE_REFRESHING : LIBRARY_LOADING;
    try {
      const state = await invoke('library_state');
      if (request !== libraryLoadSequence) return;
      acceptLibraryRefresh(state);
    } catch (error) {
      if (request === libraryLoadSequence) reportLibraryRefreshError(error);
    }
  }

  function renderLibrary() {
    const query = ui.librarySearch.value.trim();
    const collection = ui.libraryCollectionFilter.value;
    const kind = ui.libraryKindFilter.value;
    const collections = [...new Set(libraryState.items.map((item) => String(item.collection || '').trim()).filter(Boolean))].sort((a, b) => a.localeCompare(b));
    const selectedCollection = collection;
    ui.libraryCollectionFilter.replaceChildren(new Option('All collections', ''));
    for (const name of collections) ui.libraryCollectionFilter.append(new Option(name, name));
    ui.libraryCollectionFilter.value = collections.includes(selectedCollection) ? selectedCollection : '';
    const itemsById = new Map(libraryState.items.map((item) => [item.id, item]));
    const filtered = (query
      ? librarySearchHits.map((hit) => ({ hit, item: itemsById.get(hit.id) })).filter((entry) => entry.item)
      : libraryState.items.map((item) => ({ item, hit: null })))
      .filter(({ item }) => (!kind || item.kind === kind) && (!ui.libraryCollectionFilter.value || String(item.collection || '') === ui.libraryCollectionFilter.value));
    ui.libraryCount.textContent = `${filtered.length} of ${libraryState.items.length} saved ${libraryState.items.length === 1 ? 'item' : 'items'}`;
    ui.libraryItems.replaceChildren();
    for (const { item, hit } of filtered) {
      const thread = item.thread || {};
      const row = element('article', `library-item${item.id === librarySelectedId ? ' selected' : ''}`);
      row.dataset.libraryId = item.id;
      const title = element('h2', 'library-item-title', String((hit && hit.title) || thread.title || item.id));
      const commentCount = Number(item.cached_comments) > 0 ? ` · ${item.cached_comments} comments` : '';
      const matchCue = hit && hit.comment_id ? ' · Comment match' : '';
      const meta = element('p', 'library-item-meta', `${item.kind} · ${item.collection || 'Unsorted'}${matchCue}${commentCount}${item.keep_forever ? ' · keep forever' : ''}`);
      const preview = element('p', 'library-item-preview', String((hit && hit.snippet) || thread.body || '').slice(0, 180));
      const actions = element('div', 'library-item-actions');
      const open = element('button', 'button secondary', item.kind === 'post' ? 'Open cached post' : 'Open saved content');
      open.type = 'button';
      open.addEventListener('click', () => void openLibraryItem(item, hit && hit.comment_id));
      const remove = element('button', 'button danger', 'Remove');
      remove.type = 'button';
      remove.addEventListener('click', () => void removeLibraryItem(item.id));
      actions.append(open, remove);
      row.append(title, meta);
      if (preview.textContent) row.append(preview);
      row.append(actions);
      ui.libraryItems.append(row);
    }
    if (!filtered.length) {
      const emptyText = query && librarySearchStatus ? librarySearchStatus
        : libraryState.items.length ? 'No saved items match these filters.' : 'No saved items yet. Save a post or linked item while reading.';
      ui.libraryItems.append(element('p', 'muted empty', emptyText));
    }
    const selected = libraryState.items.find((item) => item.id === librarySelectedId);
    if (selected) renderLibraryDetail(selected);
    else if (!librarySelectedId) ui.libraryDetail.replaceChildren(element('p', 'muted', 'Choose a saved item to read it here. Saved content opens from disk only.'));
  }

  function scheduleLibrarySearch(delay = 200) {
    const query = ui.librarySearch.value.trim();
    const request = ++librarySearchSequence;
    window.clearTimeout(librarySearchTimer);
    if (!query) {
      librarySearchHits = [];
      librarySearchStatus = '';
      renderLibrary();
      return;
    }
    librarySearchHits = [];
    librarySearchStatus = 'Searching saved posts and comments…';
    renderLibrary();
    librarySearchTimer = window.setTimeout(async () => {
      try {
        const rows = await invoke('search_saved_library', { query, limit: 100 });
        if (request !== librarySearchSequence || query !== ui.librarySearch.value.trim()) return;
        if (!Array.isArray(rows)) throw new Error('Native library search returned an invalid result.');
        librarySearchHits = rows.filter((row) => row && typeof row.id === 'string');
        librarySearchStatus = '';
      } catch (error) {
        if (request !== librarySearchSequence || query !== ui.librarySearch.value.trim()) return;
        librarySearchHits = [];
        librarySearchStatus = `Library search failed. ${explainError(error)}`;
      }
      renderLibrary();
    }, Math.max(0, delay));
  }

  function renderLibraryDetail(item) {
    ui.libraryDetail.replaceChildren();
    const thread = item.thread || {};
    ui.libraryDetail.append(element('p', 'library-detail-meta', `${item.kind} · ${item.collection || 'Unsorted'} · saved ${formatDate(item.saved_at)}`));
    ui.libraryDetail.append(element('h2', '', String(thread.title || item.id)));
    if (item.kind === 'article' && thread.body && thread.source !== 'linked_bookmark') {
      ui.libraryDetail.append(readingButton(thread));
    }
    if (safeHttpsUrl(thread.link_url)) ui.libraryDetail.append(chooseLinkButton(thread.link_url));
    const articleBody = element('div', 'thread-body library-article-body');
    appendLinkedText(articleBody, String(thread.body || ''));
    ui.libraryDetail.append(articleBody);
    mediaByThread.set(item.id, item.media || []);
    if (item.media && item.media.length) {
      ui.libraryDetail.append(renderMedia(item.id, { collapsible: false }));
    }
    if (item.kind === 'post' && Array.isArray(thread.comments) && thread.comments.length) {
      ui.libraryDetail.append(element('p', 'muted small', `${thread.comments.length} saved comments · open the post reader for the full discussion.`));
    }
  }

  async function openLibraryItem(item, commentId = null) {
    if (!item || typeof item.id !== 'string') return;
    const operation = ++operationSequence;
    const transition = ++libraryItemOpenSequence;
    const visit = libraryVisitGeneration;
    const isCurrentOpen = () => transition === libraryItemOpenSequence && visit === libraryVisitGeneration &&
      operation === operationSequence;
    const clearOpeningStatus = () => {
      if (transition === libraryItemOpenSequence && ui.libraryStatus.textContent === LIBRARY_OPENING) {
        ui.libraryStatus.textContent = libraryItemCountStatus();
      }
    };
    ui.libraryStatus.textContent = LIBRARY_OPENING;
    if (item.kind === 'post') {
      const id = item.id;
      if (!/^t3_[A-Za-z0-9_]+$/.test(id)) {
        ui.libraryStatus.textContent = 'This saved post has an invalid local identifier.';
        return;
      }
      try {
        const flight = await readCachedThreadDownload(id);
        if (!isCurrentOpen()) return;
        const download = acceptCachedThreadFlight(id, flight);
        librarySelectedId = id;
        activeId = id;
        pendingId = null;
        const anchor = typeof commentId === 'string' && /^t1_[A-Za-z0-9_]+$/.test(commentId) ? commentId : id;
        pendingAnchor = anchor;
        ensurePostTab(download.thread, anchor, { cachedOnly: true });
        beginArticleVisit(id, true);
        expandCommentAncestors(download.thread, anchor);
        // Reveal the Reader before drawing the comment anchor.
        setTab('reader');
        draw();
        void focusAnchor(id, anchor, null);
        setFeedback('');
        setStatus('Opened saved post · no source fetch', 'ready');
        ui.libraryStatus.textContent = 'Opened saved post from the local cache.';
      } catch (error) {
        if (isCurrentOpen()) {
          ui.libraryStatus.textContent = `Could not open saved post from the local cache. ${explainError(error)}`;
          setFeedback(`Could not open this saved post from the local cache. ${explainError(error)}`, true);
          setStatus('Saved post unavailable', 'error');
        }
      } finally {
        clearOpeningStatus();
      }
      return;
    }
    try {
      const download = await invoke('open_cached_thread', { id: item.id });
      if (!isCurrentOpen()) return;
      const thread = validateThreadDownload(download, item.id, { allowNotLoaded: true });
      librarySelectedId = item.id;
      mediaByThread.set(item.id, download.media);
      if (item.kind !== 'post') {
        renderLibrary();
        renderLibraryDetail({ ...item, thread, media: download.media });
        ui.libraryStatus.textContent = 'Opened saved content from the local cache.';
        return;
      }
    } catch (error) {
      if (isCurrentOpen()) ui.libraryStatus.textContent = `Could not open saved content from the local cache. ${explainError(error)}`;
    } finally {
      clearOpeningStatus();
    }
  }

  async function runLibraryMutation(command, args = {}, success = 'Library updated.') {
    if (libraryBusy) throw new Error('Another library operation is still in progress.');
    libraryBusy = true;
    ui.libraryStatus.textContent = 'Saving to the local library…';
    try {
      const state = await invoke(command, args);
      if (command === 'save_library_post' && args.keep_forever) setFocusedOwners(args.id, [], true);
      acceptLibraryMutation(state, success);
      return state;
    } catch (error) {
      ui.libraryStatus.textContent = `Library action failed. ${explainError(error)}`;
      throw error;
    } finally { libraryBusy = false; }
  }

  async function removeLibraryItem(id) {
    try {
      await runLibraryMutation('remove_library_item', { id }, 'Saved item removed; cached post text and media are no longer protected by the library.');
      if (librarySelectedId === id) {
        librarySelectedId = null;
        renderLibrary();
      }
    } catch (_) { /* Inline library status contains the native error. */ }
  }

  function renderGroupEditor(group = null) {
    const selected = group || libraryState.groups.find((item) => item.id === ui.groupSelect.value) || null;
    const selectedId = selected ? selected.id : '';
    ui.groupSelect.replaceChildren(new Option('New group', ''));
    for (const item of libraryState.groups) ui.groupSelect.append(new Option(item.name, item.id));
    ui.groupSelect.value = selectedId;
    if (!groupEditDirty) {
      ui.groupName.value = selected ? selected.name : '';
      ui.groupSubreddits.value = selected ? selected.subreddits.join('\n') : '';
      ui.groupPostForever.checked = selected ? selected.post_cache_hours === null : false;
      ui.groupPostHours.value = String(selected && selected.post_cache_hours !== null ? selected.post_cache_hours : 48);
      ui.groupMediaForever.checked = selected ? selected.watched_media_hours === null : false;
      ui.groupMediaHours.value = String(selected && selected.watched_media_hours !== null ? selected.watched_media_hours : 24);
    }
    ui.groupDelete.disabled = !selected;
    ui.groupPostHours.disabled = ui.groupPostForever.checked;
    ui.groupMediaHours.disabled = ui.groupMediaForever.checked;
  }

  async function saveGroup() {
    const hours = (input, forever, label) => {
      if (forever.checked) return null;
      const value = Number(input.value);
      if (!Number.isInteger(value) || value < 1 || value > 8760) throw new Error(`${label} must be 1–8760 hours or forever.`);
      return value;
    };
    const name = ui.groupName.value.trim();
    if (!name) { ui.groupStatus.textContent = 'Enter a group name.'; ui.groupName.focus(); return; }
    const subreddits = [...new Set(ui.groupSubreddits.value.split(/[\s,]+/).map((value) => value.trim().replace(/^\/?r\//i, '').toLowerCase()).filter(Boolean))];
    if (subreddits.some((subreddit) => !/^[a-z0-9_]{2,21}$/.test(subreddit))) {
      ui.groupStatus.textContent = 'Use subreddit names such as soccer, one per line or separated by commas.';
      ui.groupSubreddits.focus();
      return;
    }
    const selected = libraryState.groups.find((item) => item.id === ui.groupSelect.value);
    let postHours;
    let mediaHours;
    try {
      postHours = hours(ui.groupPostHours, ui.groupPostForever, 'Linked content lifetime');
      mediaHours = hours(ui.groupMediaHours, ui.groupMediaForever, 'Watched-media lifetime');
    } catch (error) {
      ui.groupStatus.textContent = error.message;
      const field = error.message.startsWith('Post') ? ui.groupPostHours : ui.groupMediaHours;
      field.setAttribute('aria-invalid', 'true');
      field.focus();
      return;
    }
    ui.groupPostHours.removeAttribute('aria-invalid');
    ui.groupMediaHours.removeAttribute('aria-invalid');
    const group = {
      id: selected ? selected.id : (globalThis.crypto && typeof crypto.randomUUID === 'function' ? crypto.randomUUID() : `group_${Date.now().toString(36)}`),
      name, subreddits, post_cache_hours: postHours, watched_media_hours: mediaHours,
    };
    ui.groupSave.disabled = true;
    ui.groupStatus.textContent = 'Saving group…';
    let groupSaved = false;
    try {
      const state = await invoke('put_subreddit_group', { group });
      groupSaved = true;
      groupEditDirty = false;
      acceptLibraryMutation(state);
      await refreshCacheMembership();
      ui.groupStatus.textContent = 'Group saved.';
    } catch (error) {
      ui.groupStatus.textContent = groupSaved
        ? `Group saved, but cached posts could not be refreshed. ${explainError(error)}`
        : `Could not save group. ${explainError(error)}`;
    }
    finally { ui.groupSave.disabled = false; }
  }

  async function deleteGroup() {
    const group = libraryState.groups.find((item) => item.id === ui.groupSelect.value);
    if (!group) return;
    ui.groupDelete.disabled = true;
    ui.groupStatus.textContent = 'Deleting group…';
    let groupDeleted = false;
    try {
      const state = await invoke('delete_subreddit_group', { id: group.id });
      groupDeleted = true;
      groupEditDirty = false;
      acceptLibraryMutation(state);
      await refreshCacheMembership();
      ui.groupSelect.value = '';
      renderGroupEditor();
      ui.groupStatus.textContent = `Deleted “${group.name}”. Subreddits are no longer in a group.`;
    } catch (error) {
      ui.groupStatus.textContent = groupDeleted
        ? `Group deleted, but cached posts could not be refreshed. ${explainError(error)}`
        : `Could not delete group. ${explainError(error)}`;
    }
    finally { ui.groupDelete.disabled = !ui.groupSelect.value; }
  }

  async function saveCurrentPost() {
    const thread = currentThread();
    if (!thread) return;
    const collection = $('#save-post-collection').value.trim();
    const keepForever = $('#save-post-forever').checked;
    const button = $('#save-post-button');
    const status = $('#save-post-status');
    button.disabled = true;
    button.textContent = 'Saving…';
    status.textContent = 'Downloading an offline copy. You can keep browsing.';
    try {
      await runLibraryMutation('save_library_post', { id: thread.id, collection, keep_forever: keepForever }, 'Post saved in the local library.');
      if (activeId === thread.id) {
        ui.view.querySelector('.reader-library-actions')?.replaceWith(renderReaderLibraryActions(thread));
        $('#save-post-status').textContent = 'Saved for offline reading.';
        const item = libraryState.items.find((item) => item.id === thread.id);
        if (item?.media?.length) { mediaByThread.set(thread.id, item.media); refreshReaderMedia(thread.id); }
      }
    } catch (error) {
      status.textContent = `Could not save this post. ${explainError(error)}`;
    } finally { if (button.isConnected) { button.disabled = false; button.textContent = 'Save post'; } }
  }

  async function saveLinkedContent() {
    const url = ui.saveLinkUrl.value.trim();
    const kind = ui.saveLinkKind.value;
    const collection = ui.saveLinkCollection.value.trim();
    const keepForever = ui.saveLinkForever.checked;
    const status = $('#save-link-status');
    if (!url) { status.textContent = 'Enter a public link URL.'; ui.saveLinkUrl.focus(); return; }
    if (libraryBusy) { status.textContent = 'Another library operation is still in progress.'; return; }
    libraryBusy = true;
    status.textContent = 'Saving linked content and downloading its approved local media…';
    ui.saveLinkButton.disabled = true;
    try {
      const state = await invoke('save_linked_content', { url, kind, collection, keep_forever: keepForever });
      acceptLibraryMutation(state);
      status.textContent = 'Linked content saved locally.';
    } catch (error) { status.textContent = `Could not save linked content. ${explainError(error)}`; }
    finally { libraryBusy = false; ui.saveLinkButton.disabled = false; }
  }

  function openLibraryLinkForm(thread) {
    const suggestedUrl = String(thread && thread.link_url || '').trim();
    if (suggestedUrl) ui.saveLinkUrl.value = suggestedUrl;
    const hint = thread && mediaHintsByThread.get(thread.id);
    const suggestedKind = isYouTube(suggestedUrl) ? 'video'
      : /\.(?:png|jpe?g|gif|webp|avif)(?:[?#]|$)/i.test(suggestedUrl) ? 'image' : 'article';
    ui.saveLinkKind.value = ['video', 'image'].includes(hint?.kind) ? hint.kind : suggestedKind;
    const url = ui.saveLinkUrl.value.trim();
    const kind = ui.saveLinkKind.value;
    const existing = libraryState.items.find((item) => item.kind === kind && String(item.thread && item.thread.link_url || '').trim() === url);
    if (existing) {
      ui.saveLinkCollection.value = existing.collection || 'Saved';
      ui.saveLinkForever.checked = Boolean(existing.keep_forever);
    } else {
      ui.saveLinkCollection.value = defaultCollection(kind);
      ui.saveLinkForever.checked = true;
    }
    setTab('library');
    ui.saveLinkDetails.open = true;
    ui.saveLinkUrl.focus();
  }

  async function exportLibrary() {
    ui.libraryExport.disabled = true;
    ui.libraryStatus.textContent = 'Preparing library export…';
    try {
      const result = await invoke('export_library_bundle');
      ui.libraryStatus.textContent = result ? `Library exported to ${result.path || 'the selected file'}.` : 'Export cancelled.';
    } catch (error) { ui.libraryStatus.textContent = `Could not export the library. ${explainError(error)}`; }
    finally { ui.libraryExport.disabled = false; }
  }

  async function importLibrary() {
    ui.libraryImport.disabled = true;
    ui.libraryStatus.textContent = 'Choose a library bundle to import…';
    let refreshRequest;
    try {
      const result = await invoke('import_library_bundle');
      if (result === null) {
        ui.libraryStatus.textContent = 'Import cancelled.';
        return;
      }
      // Any non-cancelled reply confirms the restore. Supersede older view loads.
      libraryRestoreRefresh = 'pending';
      refreshRequest = ++libraryLoadSequence;
      let state = result;
      if (typeof result?.committed_refresh_error === 'string') {
        libraryLoaded = false;
        ui.libraryStatus.textContent = LIBRARY_RESTORE_REFRESHING;
        state = await invoke('library_state');
      }
      if (refreshRequest !== libraryLoadSequence) return;
      acceptLibraryRefresh(state);
    } catch (error) {
      if (refreshRequest === undefined) {
        ui.libraryStatus.textContent = `Could not import the library. ${explainError(error)}`;
      } else if (refreshRequest === libraryLoadSequence) {
        reportLibraryRefreshError(error);
      }
    } finally { ui.libraryImport.disabled = false; }
  }

  function bindReaderOptions() {
    for (const [id, key] of [
      ['web-destination', 'webDestination'], ['youtube-destination', 'youtubeDestination'],
      ['article-display', 'articleDisplay'], ['article-collection', 'articleCollection'],
      ['media-collection', 'mediaCollection'],
    ]) {
      const field = $('#' + id);
      if (field.tagName === 'SELECT') {
        if (Array.from(field.options).some(o => o.value === preferences[key])) field.value = preferences[key];
      } else if (typeof preferences[key] === 'string') field.value = preferences[key].slice(0, 80);
      preferences[key] = field.value;
      field.addEventListener('change', () => {
        preferences[key] = field.value.trim();
        savePreferences();
      });
    }
    const layout = mode => {
      document.documentElement.dataset.feedStyle = mode;
      for (const button of $('#feed-style').children) button.setAttribute('aria-pressed', String(mode === button.value));
    };
    layout(preferences.feedStyle === 'compact' ? 'compact' : 'cards');
    for (const button of $('#feed-style').children) button.addEventListener('click', () => {
      preferences.feedStyle = button.value;
      layout(button.value);
      savePreferences();
    });
    for (const button of $('#quick-sort').children) button.addEventListener('click', () => {
      if (ui.postSort.disabled || redditSearch) return;
      ui.postSort.value = button.value;
      ui.postSort.dispatchEvent(new Event('change'));
    });
    for (const button of document.querySelectorAll('button[data-dismiss]')) {
      button.addEventListener('click', () => button.closest('dialog').close());
    }
    ui.saveLinkKind.addEventListener('change', () => {
      const current = ui.saveLinkCollection.value.trim();
      if (!current || ['Saved', defaultCollection('article'), defaultCollection('media')].includes(current)) {
        ui.saveLinkCollection.value = defaultCollection(ui.saveLinkKind.value);
      }
    });
    $('#community-directory').addEventListener('click', showCommunityDirectory);
    $('#open-connections').addEventListener('click', () => {
      const first = ui.list.querySelector('[data-thread-id]')?.dataset.threadId;
      if (redditSearch && first && threadCache.has(first)) showConnections('post', first);
      else showConnections('community', activeSubreddit);
    });
  }

  // Build only on demand. A saved article and a subreddit are different kinds
  // of nodes, even when their display names happen to be identical.
  function communityIndex() {
    const posts = new Map(), byCommunity = new Map(), byDomain = new Map(), byCollection = new Map();
    const collections = new Map(libraryState.items.filter(x => x.kind === 'post').map(x => [x.id, x.collection]));
    function add(index, key, post) {
      if (!key) return;
      if (!index.has(key)) index.set(key, []);
      index.get(key).push(post);
    }
    const cached = new Map(libraryState.items.filter(x => x.kind === 'post').map(x => [x.id, x.thread]));
    for (const [id, thread] of threadCache) cached.set(id, thread);
    for (const [id, t] of cached) {
      if (!isSubredditListingThread(t) || !t.subreddit || !t.title) continue;
      const post = { id, title: t.title, body: t.body, community: t.subreddit.toLowerCase(),
        collection: collections.get(id), domain: isExternalWebLink(t.link_url) ? safeDomain(t.link_url) : '',
        count: t.comment_count, captured: Number(t.captured_at) || 0 };
      posts.set(id, post);
      add(byCommunity, post.community, post);
      add(byDomain, post.domain, post);
      add(byCollection, post.collection, post);
    }
    for (const feed of ['popular', 'all']) {
      const local = (listingBySubreddit.get(feed) || []).map(t => posts.get(t.id)).filter(Boolean);
      if (local.length) byCommunity.set(feed, local);
    }
    return { posts, community: byCommunity, domain: byDomain, collection: byCollection };
  }

  let stopMapObserver;
  function disposeMap() {
    stopMapObserver?.();
    stopMapObserver = null;
  }
  $('#explore').addEventListener('close', disposeMap);
  function explorePanel(title) {
    disposeMap();
    const dialog = $('#explore');
    dialog.classList.toggle('mapping', title === 'Connections');
    $('#explore-title').textContent = title;
    const content = $('#explore-content');
    content.replaceChildren();
    if (!dialog.open) dialog.showModal();
    dialog.scrollTop = 0;
    return content;
  }

  function visitCommunity(name) {
    $('#explore').close();
    setTab('browse');
    void browseSubreddit('/r/' + name);
  }

  function showCommunityDirectory() {
    const index = communityIndex();
    const panel = explorePanel('Communities');
    const filter = element('input', 'directory-filter');
    filter.type = 'search';
    filter.placeholder = 'Find or visit a subreddit';
    filter.setAttribute('aria-label', filter.placeholder);
    const list = element('div', 'directory-list');
    const summary = element('p', 'small muted');
    summary.setAttribute('role', 'status');
    const names = new Set(['popular', 'all', ...preferences.favorites, ...preferences.recent,
      ...libraryState.groups.flatMap(group => group.subreddits || []), ...index.community.keys()]);
    const drawDirectory = () => {
      list.replaceChildren();
      const query = filter.value.trim().toLowerCase().replace(/^\/?r\//, '');
      const favorites = new Set(preferences.favorites);
      const visible = [...names].filter(name => name.includes(query)).sort((a, b) =>
        Number(b === query) - Number(a === query) || Number(favorites.has(b)) - Number(favorites.has(a)) ||
        (index.community.get(b)?.length || 0) - (index.community.get(a)?.length || 0) || a.localeCompare(b));
      const valid = /^[a-z0-9_]{2,21}$/.test(query);
      if (valid && !names.has(query)) visible.unshift(query);
      summary.textContent = visible.length ? 'Browse live or explore posts on this device.' : 'No matches. Enter a subreddit name to visit it.';
      for (const name of visible) {
        const row = element('div', 'directory-row');
        const star = actionButton(favorites.has(name) ? '★' : '☆', () => {
          toggleFavorite(name);
          drawDirectory();
          Array.from(list.querySelectorAll('[data-favorite]')).find(el => el.dataset.favorite === name)?.focus();
        }, 'subreddit-star');
        star.dataset.favorite = name;
        star.setAttribute('aria-label', 'Favorite r/' + name);
        star.setAttribute('aria-pressed', String(favorites.has(name)));
        const visit = actionButton('r/' + name, () => visitCommunity(name), 'link-button directory-name');
        visit.title = 'Browse live';
        const cached = index.community.get(name)?.length || 0;
        row.append(star, visit);
        if (cached) row.append(actionButton(cached + ' local', () => showConnections('community', name, 0, index), 'link-button'));
        else row.append(actionButton('Browse live', () => visitCommunity(name), 'link-button'));
        list.append(row);
      }
    };
    filter.addEventListener('input', drawDirectory);
    filter.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {
        event.preventDefault();
        list.querySelector('.directory-name')?.click();
      }
    });
    panel.append(filter, summary, list);
    drawDirectory();
    filter.focus();
  }

  function localPosts(name, related, index) {
    const panel = explorePanel('On this device · r/' + name);
    const controls = element('div', 'feed-tools');
    const order = element('select', 'select-control');
    order.setAttribute('aria-label', 'Order local posts');
    order.append(new Option('Recently cached', 'recent'), new Option('Most comments', 'comments'));
    controls.append(actionButton('Connections', () => showConnections('community', name, 0, index)),
      actionButton('Browse live', () => visitCommunity(name)), order);
    const filter = element('input', 'directory-filter');
    filter.type = 'search';
    filter.placeholder = 'Filter cached titles';
    filter.setAttribute('aria-label', filter.placeholder);
    const list = element('div', 'local-posts');
    const drawLocal = () => {
      const query = filter.value.trim().toLowerCase();
      const matches = related.filter(t => t.title.toLowerCase().includes(query));
      matches.sort((a, b) => (order.value === 'comments' ? (b.count ?? -1) - (a.count ?? -1) : 0) || b.captured - a.captured);
      list.replaceChildren();
      if (!matches.length) list.append(element('p', 'muted', 'No matching posts on this device.'));
      for (const post of matches) {
        const row = actionButton('', () => {
          $('#explore').close();
          void openCachedSearchHit({ id: post.id });
        }, 'local-post');
        const details = ['r/' + post.community, post.domain, post.collection];
        if (Number.isSafeInteger(post.count)) details.push(post.count + ' comments on Reddit');
        row.append(element('small', 'muted', details.filter(Boolean).join(' · ')), element('strong', '', post.title));
        list.append(row);
      }
    };
    filter.addEventListener('input', drawLocal);
    order.addEventListener('change', drawLocal);
    panel.append(controls, filter, list);
    drawLocal();
    filter.focus();
  }

  // Store navigation coordinates only. A reopened map uses the current cache.
  let returnMap = null;
  function showConnections(kind, key, page = 0, index = communityIndex(), trail = [], view = {}) {
    const panel = explorePanel('Connections');
    const shared = kind === 'shared';
    const post = kind === 'post' ? index.posts.get(key) : null;
    const controls = element('div', 'feed-tools');
    const snapshotMap = () => ({kind, key, page, view: {filter: filter.value, selected, list, zoom, community: view.community,
      x: viewport.scrollLeft, y: viewport.scrollTop}});
    const follow = item => showConnections(item.kind, item.key, 0, index, [...trail.slice(-29), snapshotMap()]);
    if (trail.length) controls.append(actionButton('Back', () => {
      const last = trail[trail.length - 1];
      showConnections(last.kind, last.key, last.page, index, trail.slice(0, -1), last.view);
    }));
    if (!shared) controls.append(actionButton('Shared sites', () => follow({kind:'shared', key:'sites'})));
    controls.append(actionButton('All communities', showCommunityDirectory));
    if (kind === 'community' && index.community.has(key)) {
      controls.append(actionButton('Local feed', () => localPosts(key, index.community.get(key), index)));
    }
    if (kind === 'community' && key) controls.append(actionButton('Browse live', () => visitCommunity(key)));
    const open = id => {
      returnMap = { ...snapshotMap(), id, trail };
      $('#explore').close();
      void openCachedSearchHit({ id });
    };
    if (post) controls.append(actionButton('Read cached post', () => open(key)));
    const neighbors = [];
    if (shared) {
      for (const [site, posts] of index.domain) {
        const communities = new Map();
        for (const t of posts) communities.set(t.community, (communities.get(t.community) || 0) + 1);
        if (communities.size < 2) continue;
        neighbors.push({kind:'domain', key:site, label:site, communities, posts,
          note: posts.length + ' posts across ' + communities.size + ' communities'});
      }
      neighbors.sort((a, b) => b.communities.size - a.communities.size ||
        b.posts.length - a.posts.length || a.key.localeCompare(b.key));
    } else if (post) {
      for (const group of ['community', 'domain', 'collection']) {
        const name = post[group];
        if (name) neighbors.push({ kind: group, key: name, label: group === 'community' ? 'r/' + name : name,
          note: group + ' · ' + index[group].get(name).length + ' local' });
      }
    } else {
      const related = index[kind]?.get(key) || [];
      for (const t of [...related].sort((a, b) => b.captured - a.captured)) {
        neighbors.push({ kind: 'post', key: t.id, label: t.title, post: t,
          note: ['r/' + t.community, t.domain, t.collection].filter(Boolean).join(' · ') });
      }
    }
    const names = {post: 'Post', community: 'Community', domain: 'Website', collection: 'Collection', shared: 'Library'};
    const idOf = item => item.kind + ':' + item.key;
    const rootId = idOf({kind, key});
    const label = shared ? 'Shared sites' : post?.title || (kind === 'community' ? 'r/' + key : key);
    const filter = element('input', 'directory-filter');
    filter.type = 'search';
    filter.placeholder = shared ? 'Find a site or community' : 'Filter connections';
    filter.setAttribute('aria-label', filter.placeholder);
    filter.value = view.filter || '';
    const viewport = element('div', 'map-viewport');
    const graph = element('div', 'connection-graph');
    const hub = element('div', 'graph-hub');
    hub.append(element('small', '', names[kind]), element('strong', '', label));
    hub.title = label;
    const nodes = element('div', 'graph-branches');
    const peers = element('div', 'graph-peers');
    const preview = element('section', 'node-preview');
    preview.setAttribute('aria-label', 'Selected connection');
    const lines = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    lines.setAttribute('aria-hidden', 'true');
    graph.append(lines, hub, nodes, peers);
    viewport.append(graph);
    const board = element('div', 'map-board');
    board.append(viewport, preview);
    const toolbar = element('div', 'feed-tools map-tools');
    const range = element('span', 'small muted');
    range.setAttribute('role', 'status');
    let selected = view.selected;
    let list = view.list ?? window.matchMedia('(max-width: 760px)').matches;
    let zoom = view.zoom || 100;
    const toggle = actionButton('', () => {
      const start = page * size;
      list = !list;
      size = list ? 60 : 6;
      page = Math.floor(start / size);
      renderMap();
      const row = buttons.get(selected);
      if (row) viewport.scrollTop = Math.max(0, row.offsetTop - viewport.clientHeight / 3);
    });
    const minus = actionButton('−', () => { zoom -= 25; setView(); });
    const plus = actionButton('+', () => { zoom += 25; setView(); });
    const fit = actionButton('Fit', () => { zoom = 100; setView(); viewport.scrollTo(0, 0); });
    minus.setAttribute('aria-label', 'Zoom out');
    plus.setAttribute('aria-label', 'Zoom in');
    let size = list ? 60 : 6;
    const prev = actionButton('Previous', () => { page--; renderMap(); });
    const next = actionButton('Next', () => { page++; renderMap(); });
    toolbar.append(filter, toggle, minus, fit, plus, prev, range, next);
    panel.append(controls, toolbar, board);
    const buttons = new Map(), edges = [];
    function setView() {
      toggle.textContent = list ? 'Show map' : 'Show list';
      board.classList.toggle('as-list', list);
      minus.hidden = plus.hidden = fit.hidden = list;
      minus.disabled = zoom <= 75;
      plus.disabled = zoom >= 175;
      graph.style.setProperty('--map-zoom', zoom / 100);
      drawLines();
    }
    function drawLines() {
      lines.replaceChildren();
      if (list || !graph.isConnected || !graph.clientWidth) return;
      const rect = graph.getBoundingClientRect();
      lines.setAttribute('viewBox', '0 0 ' + rect.width + ' ' + rect.height);
      const bounds = new Map([[rootId, hub.getBoundingClientRect()]]);
      for (const [id, button] of buttons) bounds.set(id, button.getBoundingClientRect());
      for (const edge of edges) {
        const a = bounds.get(edge.from), b = bounds.get(edge.to);
        const x = a.right - rect.left, y = a.top + a.height / 2 - rect.top;
        const u = b.left - rect.left, v = b.top + b.height / 2 - rect.top;
        const mid = (x + u) / 2;
        const path = document.createElementNS(lines.namespaceURI, 'path');
        path.setAttribute('d', 'M' + x + ' ' + y + ' C' + mid + ' ' + y + ' ' + mid + ' ' + v + ' ' + u + ' ' + v);
        path.classList.toggle('active', edge.from === selected || edge.to === selected);
        edge.path = path;
        lines.append(path);
      }
    }
    const observer = new ResizeObserver(drawLines);
    observer.observe(graph);
    stopMapObserver = () => observer.disconnect();
    function select(item) {
      selected = idOf(item);
      for (const [id, btn] of buttons) btn.setAttribute('aria-pressed', String(id === selected));
      for (const edge of edges) edge.path?.classList.toggle('active', edge.from === selected || edge.to === selected);
      const t = item.post;
      preview.replaceChildren(element('small', '', names[item.kind]), element('strong', '', item.label),
        element('p', 'muted small', item.note));
      preview.scrollTop = 0;
      if (shared && item.communities) {
        preview.append(actionButton('See all posts', () => follow(item)));
        preview.append(element('small', '', 'Posts by community'));
        for (const [name, count] of [...item.communities].sort((a, b) => b[1] - a[1])) {
          preview.append(actionButton('r/' + name + ' · ' + count, () =>
            showConnections('domain', item.key, 0, index, [...trail.slice(-29), snapshotMap()],
              {community: name, list:true}), 'source-group'));
        }
        return;
      }
      if (t) {
        if (t.body) preview.append(element('p', 'node-excerpt', t.body.slice(0, 320)));
        preview.append(actionButton('Read cached post', () => open(t.id)));
      }
      preview.append(actionButton('Explore connections', () => follow(item)));
      const sources = edges.filter(e => e.to === selected).map(e => e.label);
      preview.append(element('p', 'small muted', (shared ? 'Links to ' : t ? 'Connected through ' :
        ({community: 'Community of ', collection: 'Contains ', domain: 'Linked from '})[item.kind]) + sources.join(' · ')));
    }
    function renderMap() {
      const q = filter.value.trim().toLowerCase();
      const matches = neighbors.filter(item => (!view.community || item.post?.community === view.community) &&
        (!q || (item.label + ' ' + item.note).toLowerCase().includes(q) ||
          (item.communities && [...item.communities.keys()].some(name => ('r/' + name).includes(q)))));
      page = Math.max(0, Math.min(page, Math.ceil(matches.length / size) - 1));
      const start = page * size, visible = matches.slice(start, start + size);
      prev.disabled = page === 0;
      next.disabled = start + size >= matches.length;
      prev.hidden = next.hidden = matches.length <= size;
      range.textContent = matches.length ? (start + 1) + '–' + (start + visible.length) + ' of ' + matches.length : '0 matches';
      nodes.replaceChildren();
      peers.replaceChildren();
      preview.replaceChildren();
      buttons.clear();
      edges.length = 0;
      const entries = new Map();
      function connect(parent, item, column) {
        const id = idOf(item);
        if (id === rootId) return;
        edges.push({from: idOf(parent), to: id, label: parent.label});
        if (buttons.has(id)) return;
        const button = actionButton('', () => select(item), column === nodes ? 'graph-node' : 'graph-peer');
        button.title = item.label;
        button.append(element('small', '', item.communities ? item.note : names[item.kind]), element('span', '', item.label));
        button.setAttribute('aria-label', names[item.kind] + ' · ' + item.label);
        column.append(button);
        buttons.set(id, button);
        entries.set(id, item);
      }
      for (const item of visible) connect({kind, key, label}, item, nodes);
      for (const item of visible) {
        if (list) continue;
        if (item.communities) {
          for (const [name] of [...item.communities].sort((a, b) => b[1] - a[1])) {
            if (peers.childElementCount >= 10 && !buttons.has('community:' + name)) continue;
            connect(item, {kind:'community', key:name, label:'r/' + name,
              note: index.community.get(name).length + ' local posts'}, peers);
          }
        } else if (item.post) {
          for (const group of ['community', 'domain', 'collection']) {
            const name = item.post[group];
            if (!name || (peers.childElementCount >= size && !buttons.has(group + ':' + name))) continue;
            connect(item, {kind: group, key: name, label: group === 'community' ? 'r/' + name : name,
              note: index[group].get(name).length + ' local posts'}, peers);
          }
        } else {
          const others = index[item.kind].get(item.key);
          for (const t of others.filter(t => t.id !== key).slice(0, 2)) {
            connect(item, {kind: 'post', key: t.id, label: t.title, post: t, note: 'r/' + t.community}, peers);
          }
        }
      }
      peers.hidden = !peers.childElementCount;
      graph.classList.toggle('one-hop', peers.hidden);
      if (visible.length) select(entries.get(selected) || visible[0]);
      else nodes.append(element('p', 'small muted', q ? 'No matches. Clear the filter to see all connections.' :
        shared ? 'No website appears in two different downloaded communities yet.' : 'No local posts here yet.'));
      setView();
      viewport.scrollTo(0, 0);
    }
    if (view.community) {
      hub.append(element('small', '', 'r/' + view.community));
      controls.append(actionButton('Show all from ' + key, () => showConnections(kind, key, 0, index, trail, {list:true})));
    }
    filter.addEventListener('input', () => { page = 0; renderMap(); });
    renderMap();
    viewport.scrollTo(view.x || 0, view.y || 0);
    let pan;
    viewport.addEventListener('pointerdown', e => {
      if (e.pointerType !== 'mouse' || e.button !== 0 || e.target.closest('button') || list) return;
      pan = {x: e.clientX + viewport.scrollLeft, y: e.clientY + viewport.scrollTop};
      viewport.setPointerCapture(e.pointerId);
    });
    viewport.addEventListener('pointermove', e => {
      if (pan) viewport.scrollTo(pan.x - e.clientX, pan.y - e.clientY);
    });
    viewport.addEventListener('lostpointercapture', () => { pan = null; });
    (buttons.get(selected) || filter).focus({preventScroll: true});
  }

  function toggleFavorite(name) {
    const favorites = new Set(preferences.favorites);
    if (favorites.has(name)) favorites.delete(name); else favorites.add(name);
    preferences.favorites = [...favorites].sort((a, b) => a.localeCompare(b));
    savePreferences();
    renderSubreddits();
  }

  function recordRecent(name) {
    // Existing community tabs keep their positions while switching between them.
    if (!preferences.recent.includes(name)) preferences.recent = [name, ...preferences.recent].slice(0, 30);
    savePreferences();
    renderSubreddits();
  }

  function renderSortControls() {
    const applied = redditSearch || listingSpecBySubreddit.get(activeSubreddit);
    const sort = applied?.sort ?? preferences.postSort;
    const period = applied?.period ?? preferences.topPeriod;
    for (const option of ui.postSort.options) {
      const hiddenForContext = redditSearch
        ? option.dataset.sortScope === 'subreddit'
        : option.dataset.sortScope === 'search';
      option.hidden = hiddenForContext;
      option.disabled = hiddenForContext;
    }
    ui.postSort.value = sort;
    $('#quick-sort').hidden = Boolean(redditSearch);
    for (const button of $('#quick-sort').children) {
      button.setAttribute('aria-pressed', String(button.value === sort));
      button.disabled = ui.postSort.disabled;
    }
    ui.topPeriod.value = period;
    ui.sortContractNote.hidden = redditSearch ? true : (sort === 'top' || period === 'day');
    $('#top-period-label').textContent = redditSearch ? 'Time period' : 'Top period';
    $('#top-period-wrap').hidden = redditSearch ? false : sort !== 'top';
  }

  function listingScopeUrl(subreddit, sort, period) {
    const base = `https://www.reddit.com/r/${encodeURIComponent(subreddit)}`;
    return sort === 'top'
      ? `${base}/top/?t=${encodeURIComponent(period)}`
      : `${base}/${encodeURIComponent(sort)}/`;
  }

  function isExpiredListingCursor(message) {
    return /(?:listing )?cursor expired|expired listing cursor/i.test(String(message || ''));
  }

  function communityOwnsView(community) {
    // Returning to the same view key does not restore the initiating visit.
    return community.transition === operationSequence && community.visit === searchVisitGeneration
      && community.viewAtStart === scrollView;
  }

  function searchPaginationBlocked(search) {
    const community = pendingCommunityTransition;
    // The form stays disabled until IPC settles, even if navigation supersedes it.
    return Boolean(searchPageFlight || activeRedditSearchOperation || (community &&
      communityOwnsView(community) && community.outgoingSearch === search));
  }

  function updateListingPagination() {
    const search = redditSearch;
    const searchPage = search && !search.cached ? search.search_page : null;
    const state = redditSearch ? null : listingPaginationBySubreddit.get(activeSubreddit);
    const canContinue = Boolean(state && typeof state.cursor === 'string' && state.cursor && !state.exhausted);
    const listingNeedsRefresh = isExpiredListingCursor(state?.error);
    const canSearchContinue = Boolean(searchPage && typeof searchPage.cursor === 'string' && searchPage.cursor && !searchPage.exhausted);
    const supported = Boolean(searchPage || (state && (canContinue || listingNeedsRefresh || state.exhausted || state.stopReason)));
    const searchRestartable = Boolean(search && !search.cached && search.searchPageError === 'Search cursor expired; start the search again');
    const feedLoading = checkingFeed === activeSubreddit || listingPageInFlight.has(activeSubreddit);
    ui.listingPagination.hidden = (!supported && !searchRestartable) || ui.browsePanel.hidden;
    if (!supported && !searchRestartable) {
      if (listingSentinelObserver) listingSentinelObserver.unobserve(ui.listingSentinel);
      return;
    }
    if (search && !search.cached) {
      const loading = Boolean(searchPageFlight);
      ui.listingLoadMore.hidden = !canSearchContinue && !searchRestartable;
      ui.listingLoadMore.setAttribute('aria-disabled', String(searchPaginationBlocked(search) || (!canSearchContinue && !searchRestartable)));
      ui.listingLoadMore.textContent = loading ? 'Loading more posts…' : searchRestartable ? 'Restart search' : search.searchPageError ? 'Retry loading more posts' : 'Load more posts';
      ui.listingPaginationStatus.classList.toggle('error', Boolean(search.searchPageError));
      ui.listingPaginationStatus.textContent = activeRedditSearchOperation?.restartVisit === searchVisitGeneration ? 'Restarting search…' : search.restartError || (search.searchPageError
        ? `Could not load more search results. ${search.searchPageError}`
        : loading ? 'Loading more search results…' : searchPage.exhausted ? 'End of search results.' : 'Load more search results.');
      if (listingSentinelObserver) listingSentinelObserver.unobserve(ui.listingSentinel);
      return;
    }
    if (!state) return;
    ui.listingLoadMore.hidden = state.exhausted || Boolean(state.stopReason);
    ui.listingLoadMore.setAttribute('aria-disabled', String(state.loading || feedLoading || ui.browse.disabled));
    ui.listingLoadMore.textContent = state.error
      ? (listingNeedsRefresh ? 'Refresh listing' : 'Retry loading more posts')
      : (state.loading || feedLoading ? 'Loading more posts…' : 'Load more posts');
    ui.listingPaginationStatus.classList.toggle('error', Boolean(state.error));
    const loaded = (listingBySubreddit.get(activeSubreddit) || []).length;
    ui.listingPaginationStatus.textContent = state.error
      ? `Could not load more posts. Your ${loaded} current posts remain available. ${state.error}`
      : state.stopReason || (state.exhausted
        ? `End of this listing · ${loaded} posts loaded.`
        : state.loading || feedLoading ? `Loading more posts · ${loaded} loaded…` : `Scroll to load more · ${loaded} posts loaded.`);
    const canObserve = canContinue && !state.loading && !feedLoading && !state.error && !ui.browse.disabled && !ui.browsePanel.hidden;
    if (listingSentinelObserver) {
      listingSentinelObserver.unobserve(ui.listingSentinel);
      if (canObserve) listingSentinelObserver.observe(ui.listingSentinel);
    }
  }

  async function loadNextListingPage(subreddit = activeSubreddit, background = false) {
    const state = listingPaginationBySubreddit.get(subreddit);
    if (checkingFeed === subreddit || !state || !state.cursor || state.loading || listingPageInFlight.has(subreddit) || state.exhausted || state.stopReason || isExpiredListingCursor(state.error) || (!background && (ui.browse.disabled || redditSearch || ui.browsePanel.hidden))) return;
    const flight = {};
    listingPageInFlight.set(subreddit, flight);
    state.loading = true;
    state.restoreLoadMoreFocus = !background && document.activeElement === ui.listingLoadMore;
    state.error = '';
    const request = ++state.request;
    const cursor = state.cursor;
    updateListingPagination();
    try {
      const result = await invoke('fetch_listing_page', { scope: state.scope, cursor });
      if (listingPaginationBySubreddit.get(subreddit) !== state || request !== state.request) return;
      if (!result || !Array.isArray(result.posts) || !result.listing_page || typeof result.listing_page.exhausted !== 'boolean') {
        throw new Error('The reader received an invalid continuation page.');
      }
      const returned = result.posts.filter((thread) => thread && typeof thread.id === 'string' && isSubredditListingThread(thread));
      rememberSnapshotThreads({ threads: returned });
      const current = listingBySubreddit.get(subreddit) || [];
      const seen = new Set(current.map((thread) => thread.id));
      const added = [];
      for (const thread of returned) {
        if (seen.has(thread.id)) updateThreadRowCommentCount(thread.id, threadCache.get(thread.id));
        else {
          seen.add(thread.id);
          added.push(threadCache.get(thread.id));
        }
      }
      const combined = current.concat(added);
      listingBySubreddit.set(subreddit, combined);
      const snapshotThreads = new Map((snapshot && Array.isArray(snapshot.threads) ? snapshot.threads : []).map((thread) => [thread.id, thread]));
      for (const thread of returned) snapshotThreads.set(thread.id, threadCache.get(thread.id));
      snapshot = mergeSnapshot({ diagnostics: snapshot?.diagnostics || {}, media_hints: result.media_hints || {}, link_previews: {} }, { threads: [...snapshotThreads.values()] });
      persistListings();
      const nextCursor = typeof result.listing_page.cursor === 'string' && result.listing_page.cursor ? result.listing_page.cursor : null;
      if ((nextCursor && nextCursor === cursor) || added.length === 0) {
        state.cursor = null;
        state.exhausted = false;
        state.stopReason = added.length === 0
          ? 'No new posts were returned. Loading has stopped to avoid repeating this page.'
          : 'This listing returned the same page again. Loading has stopped to avoid duplicates.';
      } else {
        state.cursor = nextCursor;
        state.exhausted = result.listing_page.exhausted || !nextCursor;
      }
      state.error = '';
      const currentBrowseView = activeSubreddit === subreddit && !redditSearch && !ui.browsePanel.hidden && scrollView === `browse:${subreddit}`;
      if (currentBrowseView) {
        const scrollBeforeAppend = window.scrollY;
        renderList({ appendOnly: true, appendedIds: new Set(added.map((thread) => thread.id)) });
        if (window.scrollY !== scrollBeforeAppend) window.scrollTo(0, scrollBeforeAppend);
      }
      else for (const thread of added) state.unrenderedIds.add(thread.id);
      if (!background) requestLinkPreviews(added);
    } catch (error) {
      if (listingPaginationBySubreddit.get(subreddit) === state && request === state.request) state.error = explainError(error);
    } finally {
      if (listingPageInFlight.get(subreddit) === flight) listingPageInFlight.delete(subreddit);
      if (listingPaginationBySubreddit.get(subreddit) === state && request === state.request) {
        const restoreFocus = state.restoreLoadMoreFocus;
        state.loading = false;
        state.restoreLoadMoreFocus = false;
        updateListingPagination();
        if (restoreFocus && [document.body, ui.listingLoadMore].includes(document.activeElement)) {
          (ui.listingLoadMore.hidden ? ui.listingPaginationStatus : ui.listingLoadMore).focus({ preventScroll: true });
        }
      } else if (activeSubreddit === subreddit) updateListingPagination();
    }
  }

  function renderList({ appendOnly = false, appendedIds = null } = {}) {
    renderSearchCommunities(appendOnly);
    document.querySelector('.listing-controls').hidden = Boolean(redditSearch?.cached || redditSearch?.feed || redditSearch?.web);
    const focusedId = ui.list.contains(document.activeElement) ? document.activeElement.closest('[data-thread-id]')?.dataset.threadId : null;
    $('#search-scope option[value="subreddit"]').textContent = `r/${activeSubreddit}`;
    $('#search-scope option[value="feed"]').textContent = `Live r/${activeSubreddit}`;
    $('#search-scope option[value="feed"]').disabled = !activeSubreddit;
    if (redditSearch?.cached || redditSearch?.web) {
      setReadingFeed([], '');
      const source = redditSearch.web ? `DuckDuckGo · ${redditSearch.subreddit ? 'r/' + redditSearch.subreddit : 'Reddit'}` : 'Downloaded';
      ui.currentSubreddit.textContent = `${source} results for “${redditSearch.query}”`;
      ui.count.textContent = `${redditSearch.hits.length} ${redditSearch.hits.length === 1 ? 'post' : 'posts'}`;
      $('#flair-filter-wrap').hidden = true;
      ui.postSort.disabled = true;
      ui.topPeriod.disabled = true;
      ui.empty.hidden = true;
      releaseMediaWatchesWithin(ui.list);
      renderCacheSearchResults(redditSearch.hits, redditSearch.query, ui.list, redditSearch.web);
      updateFetchAllMediaControl();
      restoreListingFocus(focusedId);
      updateListingPagination();
      return;
    }
    ui.postSort.disabled = !invoke || ui.list.inert;
    ui.topPeriod.disabled = !invoke || ui.list.inert;
    const sourceThreads = redditSearch ? redditSearch.threads : (listingBySubreddit.get(activeSubreddit) || []);
    const savedPosts = new Set(libraryState.items.filter(item => item.kind === 'post').map(item => item.id));
    const sourceKey = redditSearch ? `search:${redditSearch.query}` : activeSubreddit;
    if (flairSource !== sourceKey) { selectedFlair = ''; flairSource = sourceKey; }
    const flairs = [...new Set(sourceThreads.map((thread) => thread.flair).filter(Boolean))].sort();
    if (!flairs.includes(selectedFlair)) selectedFlair = '';
    const filter = $('#flair-filter');
    filter.replaceChildren(new Option('All flairs', ''));
    for (const flair of flairs) filter.append(new Option(flair, flair));
    filter.value = selectedFlair;
    $('#flair-filter-wrap').hidden = flairs.length === 0;
    const threads = selectedFlair ? sourceThreads.filter((thread) => thread.flair === selectedFlair) : sourceThreads;
    renderSortControls();
    const current = activeSubreddit || (threads.length ? threads[0].subreddit : '');
    ui.currentSubreddit.textContent = redditSearch ? `${redditSearch.subreddit ? `r/${redditSearch.subreddit}` : 'Reddit'} results for “${redditSearch.query}”` : (current ? `Posts in r/${current}` : 'Choose a subreddit');
    ui.count.textContent = `${threads.length} ${threads.length === 1 ? 'post' : 'posts'}`;
    if (redditSearch?.feed) {
      ui.currentSubreddit.textContent = `Live ${redditSearch.subreddit ? 'r/' + redditSearch.subreddit : 'Popular'} · Hot · “${redditSearch.query}”`;
      ui.count.textContent = `${threads.length} of ${redditSearch.scanned} posts`;
    }
    updateFetchAllMediaControl();
    if (!appendOnly) {
      releaseMediaWatchesWithin(ui.list);
      ui.list.replaceChildren();
    }
    ui.empty.hidden = threads.length > 0;
    ui.empty.textContent = redditSearch ? `No Reddit posts found for “${redditSearch.query}”. Try another query or sort.` : 'Fetch a subreddit above. Previously fetched posts remain available here.';
    if (redditSearch?.feed) ui.empty.textContent = `No matches in ${redditSearch.scanned} live posts. Try fewer words or use Options to search Reddit via DuckDuckGo.`;
    threads.forEach((thread, index) => {
      if (appendOnly && (!appendedIds || !appendedIds.has(thread.id) || ui.list.querySelector(`[data-thread-id="${CSS.escape(thread.id)}"]`))) return;
      const card = element('article', 'thread-item');
      if (appendOnly) card.classList.add('thread-item-appended');
      card.dataset.threadId = thread.id;
      card.dataset.threadIndex = String(index);
      card.setAttribute('aria-current', String(thread.id === activeId));
      card.setAttribute('aria-busy', String(thread.id === pendingId));
      const sub = subredditLink(thread.subreddit);
      const title = element('span', 'thread-title', thread.title);
      const open = element('button', 'thread-open');
      open.type = 'button';
      const preview = snapshot && snapshot.link_previews && snapshot.link_previews[thread.id];
      const previewUrl = preview && localAssetUrl(preview.thumbnail);
      const thumb = element('span', 'thread-thumb', previewUrl ? '' : linkPreviewMark(preview, thread));
      thumb.dataset.previewFor = thread.id;
      if (preview && preview.domain) thumb.title = String(preview.domain);
      if (previewUrl) {
        const image = element('img', '', '');
        image.src = previewUrl;
        image.alt = '';
        image.loading = 'lazy';
        thumb.append(image);
      }
      const meta = element('span', 'thread-meta');
      if (thread.flair) meta.append(flairButton(thread.flair));
      meta.append(sub);
      const commentCount = Number(thread.comment_count);
      if (thread.comment_count !== null && thread.comment_count !== undefined && Number.isSafeInteger(commentCount) && commentCount >= 0) {
        const label = `${commentCount} ${commentCount === 1 ? 'comment' : 'comments'}`;
        const count = element('span', 'thread-comment-count', label);
        count.title = 'Total comments reported by Reddit';
        meta.append(count);
      } else if (loadedThreadIds.has(thread.id) && Array.isArray(thread.comments)) {
        const cachedCount = thread.comments.length;
        const count = element('span', 'thread-comment-count cached', `${cachedCount} cached`);
        count.title = `${cachedCount} comments stored locally; total Reddit comment count is unavailable.`;
        meta.append(count);
      }
      if (isExternalWebLink(thread.link_url)) meta.append(element('span', 'thread-domain', safeDomain(thread.link_url)));
      open.append(thumb, element('span', 'thread-open-copy'));
      open.lastChild.append(title);
      if (thread.body && !thread.body.startsWith('https://www.reddit.com/r/')) {
        const excerpt = element('span', 'feed-excerpt', thread.body.slice(0, 360));
        excerpt.setAttribute('aria-hidden', 'true');
        open.lastChild.append(excerpt);
      }
      if (savedPosts.has(thread.id)) {
        meta.append(element('span', 'feed-saved', 'Saved'));
      }
      if (thread.link_url && safeHttpsUrl(thread.link_url) && isExternalWebLink(thread.link_url)) {
        meta.append(chooseLinkButton(thread.link_url));
      }
      const main = element('div', 'thread-main');
      main.append(open, meta);
      open.addEventListener('click', (event) => {
        if (event.metaKey || event.ctrlKey) openPostInBackground(thread);
        else void selectThread(thread.id, thread.id);
      });
      open.addEventListener('auxclick', (event) => {
        if (event.button === 1) { event.preventDefault(); openPostInBackground(thread); }
      });
      const actions = element('div', 'thread-card-actions');
      const background = element('button', 'link-button background-tab-open', 'Open in background');
      background.type = 'button';
      background.textContent = '';
      background.innerHTML = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><rect x="7" y="7" width="14" height="14" rx="2"/><path d="M16 7V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h2"/></svg>';
      background.title = 'Open in background tab (⌘/Ctrl-click or middle-click)';
      background.setAttribute('aria-label', `Open ${thread.title} in a background tab`);
      background.addEventListener('click', () => openPostInBackground(thread));
      actions.append(background);
      const hint = mediaHintsByThread.get(thread.id);
      const assets = mediaByThread.get(thread.id) || [];
      const cachedKinds = [...new Set(assets.map((asset) => asset && asset.kind).filter((kind) => ['image', 'video', 'audio'].includes(kind)))];
      if (hint?.kind === 'video' && !cachedKinds.includes('video')) void prepareVideoStreamCandidate(thread.id);
      const kindLabel = (kind) => ({ image: 'image', video: 'video', audio: 'audio', media: 'media' })[kind] || 'media';
      const cachedLabel = cachedKinds.length ? `Cached ${cachedKinds.map(kindLabel).join(' + ')}` : '';
      const hintedLabel = hint && ['image', 'video', 'audio', 'media'].includes(hint.kind)
        ? `${kindLabel(hint.kind)}${Number(hint.count) > 1 ? ` · ${Number(hint.count)}` : ''}` : '';
      const hintCue = hintedLabel ? `${hintedLabel[0].toUpperCase()}${hintedLabel.slice(1)}` : '';
      const cue = cachedLabel || hintCue;
      const articleLink = isExternalWebLink(thread.link_url) && !['video', 'image', 'audio'].includes((hint && hint.kind) || '') && !cachedKinds.some((kind) => ['video', 'image', 'audio'].includes(kind));
      if (articleLink) {
        const external = element('button', 'link-button open-web-link', 'Open link');
        external.type = 'button';
        external.setAttribute('aria-label', `Open external link for ${thread.title}`);
        external.addEventListener('click', (event) => { event.stopPropagation(); void openWebLink(thread.link_url, event.shiftKey); });
        actions.append(external);
      }
      if (cue) {
        actions.append(element('span', cachedLabel ? 'media-kind-cue cached' : 'media-kind-cue', cue));
        const expanded = inlineExpanded.has(thread.id);
        const streamReady = hint?.kind === 'video' && Boolean(videoStreamCandidates.get(thread.id)?.candidate) && supportsNativeHls() && !cachedKinds.includes('video');
        const verb = expanded ? 'Hide' : (streamReady ? 'Play' : cachedLabel ? 'Show' : 'Load');
        const actionKind = cachedKinds.length > 1 ? 'media' : (cachedKinds[0] || (hint && hint.kind) || 'media');
        const mediaButton = element('button', 'button secondary inline-media-toggle', streamReady && !expanded ? 'Play video' : `${verb} ${kindLabel(actionKind)}`);
        mediaButton.type = 'button';
        mediaButton.dataset.testid = 'inline-media-toggle';
        mediaButton.setAttribute('aria-expanded', String(expanded));
        mediaButton.addEventListener('click', () => void toggleInlineMedia(thread.id, card));
        actions.append(mediaButton);
        if (invoke && !['linked', 'linked_bookmark'].includes(thread.source)) actions.append(mediaSaveButton(thread.id));
      }
      const inline = element('div', 'inline-media');
      inline.hidden = !inlineExpanded.has(thread.id);
      inline.dataset.inlineMediaFor = thread.id;
      if (inlineExpanded.has(thread.id) && mediaByThread.has(thread.id)) inline.append(renderMedia(thread.id, { collapsible: false, inline: true }));
      card.append(main, actions, inline);
      ui.list.append(card);
    });
    setReadingFeed(threads, sourceKey + ':' + selectedFlair);
    if (!appendOnly) restoreListingFocus(focusedId);
    updateListingPagination();
    scheduleAutomaticMedia();
  }

  function subredditLink(name) {
    const link = element('a', 'thread-subreddit subreddit', `r/${name}`);
    link.href = `https://www.reddit.com/r/${encodeURIComponent(name)}/`;
    link.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      void browseSubreddit(`/r/${name}`);
    });
    return link;
  }

  function threadPermalink(thread) {
    return thread.permalink || `https://www.reddit.com/r/${encodeURIComponent(thread.subreddit)}/comments/${thread.id.replace(/^t3_/, '')}/`;
  }

  async function copyThreadLink(thread) {
    const url = threadPermalink(thread);
    try {
      await navigator.clipboard.writeText(url);
      toast('Thread link copied');
    } catch (error) {
      const input = element('textarea');
      input.value = url;
      input.style.position = 'fixed';
      input.style.opacity = '0';
      document.body.append(input);
      input.select();
      const copied = document.execCommand('copy');
      input.remove();
      if (copied) toast('Thread link copied');
      else toast(`Copy this thread link: ${url}`);
    }
  }

  function flairButton(flair) {
    const button = element('button', 'post-flair', flair);
    button.type = 'button';
    button.setAttribute('aria-label', `Filter posts by ${flair}`);
    button.setAttribute('aria-pressed', String(selectedFlair === flair));
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      selectedFlair = selectedFlair === flair ? '' : flair;
      setTab('browse');
      renderList();
    });
    return button;
  }
  $('#flair-filter').addEventListener('change', (event) => { selectedFlair = event.target.value; renderList(); });

  function requestLinkPreviews(threads) {
    if (!invoke || !Array.isArray(threads)) return;
    const ids = [...new Set(threads.map((thread) => thread && thread.id).filter((id) => typeof id === 'string' && id))]
      .filter((id) => {
        const preview = snapshot && snapshot.link_previews && snapshot.link_previews[id];
        if (preview && localAssetUrl(preview.thumbnail)) {
          linkPreviewCompleted.add(id);
          return false;
        }
        return !linkPreviewCompleted.has(id) && !linkPreviewRequests.has(id);
      });
    if (!ids.length) return;
    ids.forEach((id) => linkPreviewRequests.add(id));
    void fetchLinkPreviewBatches(ids);
  }

  async function fetchLinkPreviewBatches(ids) {
    // Publish each small group as it completes instead of waiting for every
    // thumbnail in the listing (including slow or unavailable hosts).
    for (let start = 0; start < ids.length; start += 4) {
      const batch = ids.slice(start, start + 4);
      try {
        const result = await invoke('fetch_link_previews', { ids: batch });
        const previews = result && result.link_previews && typeof result.link_previews === 'object' ? result.link_previews : result;
        // Thumbnails can change a refreshed row's height after the first paint.
        const restore = !ui.browsePanel.hidden && window.scrollY > 0
          ? readingAnchor(ui.list, '.thread-item') : null;
        for (const id of batch) {
          linkPreviewRequests.delete(id);
          if (!snapshot || !Array.isArray(snapshot.threads)) continue;
          const thread = snapshot.threads.find((item) => item.id === id);
          const preview = previews && previews[id];
          if (!thread) continue;
          if (!preview || typeof preview !== 'object') {
            if (!thread.thumbnail_url) linkPreviewCompleted.add(id);
            continue;
          }
          const previewsById = { ...(snapshot.link_previews || {}) };
          const thumbnail = localAssetUrl(preview.thumbnail);
          previewsById[id] = { ...preview, thumbnail: thumbnail || undefined };
          snapshot.link_previews = previewsById;
          patchLinkPreviewRow(id, thread, previewsById[id]);
          if (thumbnail || !(preview.thumbnail_url || thread.thumbnail_url)) linkPreviewCompleted.add(id);
        }
        restore?.();
      } catch (_) {
        batch.forEach((id) => linkPreviewRequests.delete(id));
      }
    }
  }

  function patchLinkPreviewRow(id, thread, preview) {
    const thumb = [...ui.list.querySelectorAll('[data-preview-for]')]
      .find((node) => node.dataset.previewFor === id);
    if (!thumb || !thumb.closest('.thread-item') || thumb.closest('.thread-item').dataset.threadId !== id) return;
    thumb.replaceChildren();
    const url = localAssetUrl(preview.thumbnail);
    if (url) {
      const image = element('img');
      image.src = url;
      image.alt = '';
      image.loading = 'lazy';
      thumb.append(image);
    } else thumb.textContent = linkPreviewMark(preview, thread);
    thumb.title = preview.domain ? String(preview.domain) : '';
  }

  function linkPreviewMark(preview, thread) {
    const kind = String(preview && preview.kind || '').toLowerCase();
    if (kind === 'video') return '▶';
    if (kind === 'image') return '▧';
    if (kind === 'article' || isExternalWebLink(thread.link_url)) return '↗';
    return '•';
  }

  function mediaSaveButton(id) {
    const button = element('button', 'button secondary save-cached-media');
    button.type = 'button';
    button.dataset.saveMediaFor = id;
    button.addEventListener('click', () => void savePostMedia(id));
    updateMediaButton(button, id);
    return button;
  }

  function updateMediaButton(button, id) {
    const save = mediaSaves.get(id);
    const collection = save?.collection || defaultCollection('media');
    button.textContent = save?.label || 'Save to Library';
    button.title = save?.error || (save?.itemId ? 'Saved in Library · ' + collection :
      'Download and keep an offline copy in Library · ' + collection);
    button.disabled = Boolean(save && !save.error);
    button.classList.toggle('save-error', Boolean(save?.error));
  }

  function syncMediaButtons(id) {
    document.querySelectorAll('[data-save-media-for="' + CSS.escape(id) + '"]').forEach(button => updateMediaButton(button, id));
  }

  async function savePostMedia(id) {
    if (mediaSaves.has(id) && !mediaSaves.get(id).error) return;
    const collection = defaultCollection('media');
    const save = { collection, label: 'Downloading…' };
    mediaSaves.set(id, save);
    syncMediaButtons(id);
    try {
      if (!(mediaByThread.get(id) || []).some(asset => localAssetUrl(asset?.url))) {
        const download = await getThreadDownload(id);
        if (!download.media.some(asset => localAssetUrl(asset?.url))) throw new Error('No local media was returned.');
      }
      // Reveal a local player for a pre-load save, without interrupting playback.
      const region = ui.list.querySelector('[data-inline-media-for="' + CSS.escape(id) + '"]');
      if (region && !region.querySelector('.media-section, .streaming-media-panel, .inline-media-progress')) {
        inlineExpanded.add(id);
        region.hidden = false;
        region.replaceChildren(renderMedia(id, { collapsible: false, inline: true }));
        const toggle = region.closest('.thread-item').querySelector('.inline-media-toggle');
        if (toggle) {
          toggle.textContent = 'Hide media';
          toggle.setAttribute('aria-expanded', 'true');
        }
      }
      if (activeId === id && ui.view.querySelector('.reader-media-pending') && !readerMediaStates.get(id)?.loading) refreshReaderMedia(id);
      save.label = 'Saving to Library…';
      syncMediaButtons(id);
      const state = await runLibraryMutation('save_cached_content', { id, content: 'media', collection });
      save.itemId = state.saved_item_id;
      save.label = 'Saved to Library';
      toast('Saved offline in Library · ' + collection);
    } catch (error) {
      save.label = 'Retry save';
      if (String(error).includes("Download this post's media first")) invalidateThreadMedia(id);
      save.error = 'Could not save media. ' + explainError(error);
      toast(save.error);
    } finally { syncMediaButtons(id); }
  }

  function saveCopyButton(id, content, label) {
    const button = element('button', 'button secondary save-cached-' + content, label);
    button.type = 'button';
    button.title = 'Keep a separate offline copy in ' + defaultCollection(content) + ' after the post leaves the cache.';
    button.addEventListener('click', async () => {
      button.disabled = true;
      button.textContent = 'Saving…';
      try {
        const collection = defaultCollection(content);
        await runLibraryMutation('save_cached_content', { id, content, collection }, 'Saved an offline copy to the Library.');
        button.textContent = 'Saved to Library';
      } catch (error) {
        button.textContent = label;
        button.disabled = false;
        toast(`Could not save an offline copy. ${explainError(error)}`);
      }
    });
    return button;
  }

  function renderLinkArticle(thread, state) {
    const panel = element('section', 'link-article-panel');
    panel.setAttribute('aria-label', `Linked article for ${thread.title}`);
    if (state.status === 'loading') panel.append(element('p', 'small muted', 'Loading readable article…'));
    else if (state.status === 'error' || state.status === 'cache_miss') {
      const miss = state.status === 'cache_miss';
      panel.append(element('p', miss ? 'small muted' : 'small error-text', miss ? 'No readable article text is available on disk.' : state.message));
      const action = element('button', 'button secondary', state.retryCached ? 'Retry local lookup' : 'Fetch article');
      action.type = 'button';
      action.addEventListener('click', () => void loadArticle(state, state.retryCached === true));
      panel.append(action);
    } else if (state.article) {
      panel.append(element('h2', 'link-article-title', state.article.title || thread.title));
      if (state.article.url) panel.append(element('p', 'link-article-domain muted small', safeDomain(state.article.url)));
      const body = element('div', 'link-article-body');
      appendLinkedText(body, state.article.body || 'No readable article text was found.');
      if (preferences.articleDisplay === 'preview') {
        const preview = element('details', 'article-preview');
        preview.append(element('summary', '', 'Show article text'), body);
        const excerpt = element('p', 'article-excerpt', (state.article.body || '').slice(0, 320));
        preview.addEventListener('toggle', () => { excerpt.hidden = preview.open; });
        panel.append(excerpt, preview);
      } else panel.append(body);
      const openSource = element('button', 'link-button open-web-link', 'Open original link');
      openSource.type = 'button';
      openSource.addEventListener('click', event => void openWebLink(state.article.url || thread.link_url, event.shiftKey));
      const tools = element('div', 'feed-tools');
      tools.append(readingButton(state.article), saveCopyButton(thread.id, 'article', 'Save article text'), openSource);
      panel.insertBefore(tools, panel.querySelector('.article-excerpt, .link-article-body'));
    }
    return panel;
  }

  function safeDomain(value) {
    try { return new URL(value).hostname; } catch (_) { return ''; }
  }

  function appendLinkedText(container, value) {
    const text = String(value || '');
    // Reddit's text capture can pad both parts of a Markdown link with spaces.
    // Keep the label as text and apply the same HTTPS checks as for bare links.
    const pattern = /\[([^\[\]\n]{1,2048})\]\s*\(\s*(https:\/\/(?:[^\s()<>"'`]|\([^\s()<>"'`]*\))+)\s*\)|https:\/\/[^\s<>"'`]+/gi;
    let cursor = 0;
    for (const match of text.matchAll(pattern)) {
      const start = match.index;
      const label = match[1]?.trim();
      let candidate = match[2] || match[0];
      if (!match[2]) {
        while (/[.,;:!?]$/.test(candidate)) candidate = candidate.slice(0, -1);
        while (candidate.endsWith(')') && (candidate.match(/\(/g) || []).length < (candidate.match(/\)/g) || []).length) candidate = candidate.slice(0, -1);
        while (candidate.endsWith(']') && (candidate.match(/\[/g) || []).length < (candidate.match(/\]/g) || []).length) candidate = candidate.slice(0, -1);
      }
      if (!candidate || start < cursor) continue;
      container.append(document.createTextNode(text.slice(cursor, start)));
      const url = safeHttpsUrl(candidate);
      if (!url) {
        container.append(document.createTextNode(match[2] ? match[0] : candidate));
      } else {
        const link = element('a', 'reader-text-link', label || candidate);
        link.href = url;
        link.title = url;
        link.setAttribute('aria-label', (label ? label + ' · ' : 'Open link ') + safeDomain(url));
        link.addEventListener('click', (event) => {
          event.preventDefault();
          if (event.shiftKey && isExternalWebLink(url)) chooseLink(url);
          else void openTextLink(url, event.metaKey || event.ctrlKey);
        });
        link.addEventListener('auxclick', (event) => { if (event.button === 1) { event.preventDefault(); void openTextLink(url, true); } });
        container.append(link);
      }
      cursor = start + (match[2] ? match[0].length : candidate.length);
    }
    container.append(document.createTextNode(text.slice(cursor)));
  }

  function safeHttpsUrl(value) {
    try {
      const url = new URL(value);
      return url.protocol === 'https:' && !url.username && !url.password ? url.href : null;
    } catch (_) { return null; }
  }

  function isExternalWebLink(value) {
    try {
      const url = new URL(value);
      return ['http:', 'https:'].includes(url.protocol) && !url.username && !url.password &&
        url.hostname !== 'reddit.com' && !url.hostname.endsWith('.reddit.com');
    } catch (_) { return false; }
  }

  function beginArticleVisit(id, cachedOnly) {
    articleVisit = { id, cachedOnly, state: null };
  }

  function eligibleArticleSource(thread) {
    if (!thread || /\bgoal[ -]?clip\b/i.test(thread.flair || '') ||
        !isExternalWebLink(thread.link_url) || mediaHintsByThread.has(thread.id) ||
        mediaByThread.get(thread.id)?.length) return null;
    return thread.link_url;
  }

  function reconcileArticleSlot(thread) {
    if (articleVisit?.id !== thread.id) beginArticleVisit(thread.id, hasCachedPostTab(thread.id));
    const source = eligibleArticleSource(thread);
    let slot = ui.view.querySelector('.reader-article-slot');
    if (!source) {
      articleVisit.state = null;
      slot?.remove();
      return;
    }
    if (articleVisit.state?.source !== source) {
      articleVisit.state = { id: thread.id, source, status: 'idle' };
    } else if (slot) return; // Leave same-source results and requests alone.
    const state = articleVisit.state;
    if (!slot) {
      slot = element('div', 'reader-article-slot');
      ui.view.querySelector('.reader-media-slot').before(slot);
    }
    if (state.status === 'idle') void loadArticle(state, articleVisit.cachedOnly || preferences.articleDisplay === 'manual');
    else slot.replaceChildren(renderLinkArticle(thread, state));
  }

  function ownsArticlePanel(state) {
    return articleVisit?.state === state && activeId === state.id && !ui.view.hidden &&
      eligibleArticleSource(currentThread()) === state.source;
  }

  function refreshArticlePanel(state) {
    if (!ownsArticlePanel(state)) return;
    const slot = ui.view.querySelector('.reader-article-slot');
    if (slot) slot.replaceChildren(renderLinkArticle(currentThread(), state));
  }

  async function loadArticle(state, cachedOnly) {
    if (!ownsArticlePanel(state) || state.status === 'loading') return;
    state.status = 'loading';
    state.retryCached = false;
    refreshArticlePanel(state);
    const { id, source } = state;
    const args = { id, cached_only: cachedOnly, expected_source: source };
    try {
      let pending;
      if (cachedOnly) pending = invoke('fetch_link_article', args);
      else {
        const key = JSON.stringify([id, source]);
        // For a cached visit, only the Fetch article button reaches this branch.
        pending = liveArticleRequests.get(key);
        if (!pending) {
          pending = invoke('fetch_link_article', args);
          liveArticleRequests.set(key, pending);
          const clear = () => { if (liveArticleRequests.get(key) === pending) liveArticleRequests.delete(key); };
          pending.then(clear, clear);
        }
      }
      const result = await pending;
      if (cachedOnly && result?.status === 'cache_miss') state.status = 'cache_miss';
      else if (result?.status === 'loaded' && result.source === source && (!cachedOnly || result.cached === true)) {
        state.status = 'loaded';
        state.article = result;
      } else throw new Error('Native command returned an invalid article response.');
    } catch (error) {
      state.status = 'error';
      state.retryCached = cachedOnly;
      state.message = `${cachedOnly ? 'Could not check the local article cache.' : 'Could not load article.'} ${explainError(error)}`;
    } finally {
      refreshArticlePanel(state);
    }
  }

  function actionButton(label, action, style = 'button secondary') {
    const button = element('button', style, label);
    button.type = 'button';
    button.addEventListener('click', action);
    return button;
  }

  function defaultCollection(kind) {
    const value = kind === 'article' ? preferences.articleCollection : preferences.mediaCollection;
    return (typeof value === 'string' && value.trim()) || (kind === 'article' ? 'Articles' : 'Media');
  }

  function readingButton(article) {
    return actionButton('Reading view', () => {
      const dialog = $('#article-reader');
      $('#article-heading').textContent = article.title || 'Article';
      $('#article-domain').textContent = safeDomain(article.url || article.link_url);
      const text = $('#article-text');
      text.replaceChildren();
      for (const paragraph of article.body.split(/\n\s*\n/)) {
        const p = element('p');
        appendLinkedText(p, paragraph);
        text.append(p);
      }
      dialog.showModal();
      dialog.scrollTop = 0;
    });
  }

  function isYouTube(url) {
    return ['www.youtube.com', 'youtube.com', 'm.youtube.com', 'music.youtube.com', 'youtu.be'].includes(safeDomain(url));
  }

  function chooseLinkButton(url) {
    return actionButton('Open with…', () => chooseLink(url), 'link-button choose-link');
  }

  function chooseLink(url) {
    const dialog = $('#link-picker');
    $('#link-target').textContent = url;
    const options = $('#link-options');
    options.replaceChildren();
    const destinations = [['reader', 'Hrungnir'], ['browser', 'Default browser']];
    if (isYouTube(url)) destinations.unshift(['muninn', 'Muninn']);
    for (const [value, label] of destinations) {
      options.append(actionButton(label, () => {
        dialog.close();
        void openWebLink(url, false, value);
      }));
    }
    if (isExternalWebLink(url)) options.append(actionButton('Save offline…', () => {
      dialog.close();
      if ($('#article-reader').open) $('#article-reader').close();
      openLibraryLinkForm({ link_url: url });
    }));
    dialog.showModal();
  }

  async function openWebLink(url, choose = false, override = null) {
    const youtube = isYouTube(url) && preferences.youtubeDestination !== 'inherit';
    const destination = override || (youtube ? preferences.youtubeDestination : preferences.webDestination);
    if (choose || destination === 'ask') return chooseLink(url);
    try {
      await invoke('open_web_link', destination === 'reader' ? { url } : { url, destination });
    } catch (error) {
      toast(`Could not open link. ${explainError(error)}`);
      if (destination === 'muninn') chooseLink(url);
    }
  }

  async function openTextLink(value, background = false) {
    const url = new URL(value);
    const reddit = url.hostname === 'reddit.com' || url.hostname.endsWith('.reddit.com');
    const post = reddit && url.pathname.match(/^\/r\/([a-z0-9_]{2,21})\/comments\/([a-z0-9]+)(?:\/|$)/i);
    if (!post) {
      const subreddit = reddit && url.pathname.match(/^\/r\/([a-z0-9_]{2,21})\/?$/i);
      if (subreddit) return browseSubreddit(`/r/${subreddit[1]}`);
      return openWebLink(value);
    }
    const id = `t3_${post[2]}`;
    if (background && hasCachedPostTab(id)) return;
    const known = threadCache.get(id);
    if (known && !unavailableThreadIds.has(id)) {
      if (background) openPostInBackground(known);
      else await selectThread(id);
      return;
    }
    const transition = background ? null : ++operationSequence;
    if (!background) { setTab('reader'); setReaderMessage('Opening linked post…'); }
    try {
      const requestOwners = ownerGeneration(id);
      const result = await invoke('open_link_post', { url: value });
      const current = currentDownloadIfSuperseded(result, id, requestOwners);
      const thread = current ? current.thread : acceptThreadDownload(result, id, requestOwners);
      if (!current) mediaByThread.set(id, result.media);
      if (background) ensurePostTab(thread, id, { activate: false });
      else if (transition === operationSequence) {
        activeId = id;
        ensurePostTab(thread, id);
        beginArticleVisit(id, false);
        browseDraftOpen = false;
        pendingAnchor = null;
        draw();
        window.scrollTo(0, 0);
      }
    } catch (error) { toast(`Could not open linked post. ${explainError(error)}`); }
  }

  function makeCommentTree(thread) {
    const byParent = new Map();
    for (const comment of thread.comments || []) {
      const siblings = byParent.get(comment.parent_id) || [];
      siblings.push(comment);
      byParent.set(comment.parent_id, siblings);
    }
    return byParent;
  }

  function findComment(thread, id) {
    return (thread.comments || []).find((comment) => comment.id === id) || null;
  }

  async function focusAnchor(threadId, anchor, node) {
    document.querySelectorAll('.anchor-target').forEach((item) => item.classList.remove('anchor-target'));
    if (node) node.classList.add('anchor-target');
    const key = `${threadId}:${anchor}`;
    const tab = preferences.postTabs.find((item) => item.id === threadId);
    if (tab && tab.anchor !== anchor) { tab.anchor = anchor; savePreferences(); }
    if (lastSavedPosition === key) return;
    const save = ++positionSaveSequence;
    const visit = searchVisitGeneration;
    const operation = operationSequence;
    lastSavedPosition = key;
    try {
      pendingPositionSaves++;
      await invoke('save_position', { id: threadId, anchor });
      if (save === positionSaveSequence && snapshot) snapshot.position = [threadId, anchor];
    } catch (error) {
      if (save !== positionSaveSequence || lastSavedPosition !== key) return;
      lastSavedPosition = null;
      if (visit === searchVisitGeneration && operation === operationSequence) {
        toast(`Could not save reading position: ${explainError(error)}`);
      }
    } finally {
      pendingPositionSaves--;
    }
  }

  const focusedCommentIdsByThread = new Map();
  const focusedOwnerGeneration = new Map();
  const ownerGeneration = (id) => focusedOwnerGeneration.get(id) || 0;
  const advanceOwnerGeneration = (id) => focusedOwnerGeneration.set(id, ownerGeneration(id) + 1);

  function setFocusedOwners(id, ids, reconcile, authoritative = true) {
    const eligible = Array.isArray(ids) ? [...new Set(ids.filter((commentId) => typeof commentId === 'string'))] : [];
    const previous = focusedCommentIdsByThread.get(id) || [];
    const changed = eligible.length !== previous.length || eligible.some((commentId) => !previous.includes(commentId));
    if (authoritative || changed) advanceOwnerGeneration(id);
    focusedCommentIdsByThread.set(id, eligible);
    if (reconcile && changed) reconcileFocusedReplyButtons(id, eligible);
  }
  const focusedRepliesInFlight = new Map();

  function readableComment(text) {
    // Older cached comments may contain the player's entire failure UI.
    // Require both the specific rule and error message to preserve authored CSS.
    return (text || '').replace(/\.buffering-track-fill\s*\{\s*stroke-dasharray:\s*100;\s*stroke-dashoffset:\s*50;\s*\}\s*Sorry, something went wrong when loading this video\.\s*View in app/g, '[Video unavailable offline]');
  }

  function renderCommentVideo(thread, comment) {
    const panel = element('div', 'comment-video');
    const status = element('span', 'small muted', 'Loading video…');
    status.setAttribute('role', 'status');
    const retry = element('button', 'button secondary', 'Load video');
    retry.type = 'button';
    retry.hidden = true;
    const source = element('a', 'small', 'Original comment');
    source.href = `https://www.reddit.com/comments/${thread.id.slice(3)}/_/${comment.id.slice(3)}/`;
    source.addEventListener('click', event => { event.preventDefault(); void openWebLink(source.href, event.shiftKey); });
    source.hidden = true;
    panel.append(status, retry, source);
    const mediaId = `t3_comment_${thread.id.slice(3)}_${comment.id.slice(3)}`;
    let busy = false;
    async function load(cachedOnly) {
      if (busy || !panel.isConnected || activeId !== thread.id) return;
      busy = true;
      status.textContent = cachedOnly ? 'Checking offline video…' : 'Loading video…';
      retry.hidden = source.hidden = true;
      try {
        const asset = await invoke('fetch_comment_video', {
          post_id: thread.id, comment_id: comment.id, cached_only: cachedOnly,
        });
        if (!panel.isConnected || activeId !== thread.id) return;
        if (!asset && cachedOnly) {
          status.textContent = 'Video isn’t cached yet.';
          retry.hidden = false;
          return;
        }
        const url = localAssetUrl(asset?.url);
        if (!url || asset.kind !== 'video') throw new Error('No local video');
        const video = element('video', 'comment-player');
        video.controls = true;
        video.playsInline = true;
        video.preload = 'metadata';
        video.setAttribute('aria-label', 'Video from ' + (comment.author || 'comment'));
        const poster = localAssetUrl(asset.poster);
        if (poster) video.poster = poster;
        installMediaWatchTracking(video, mediaId, asset.name);
        video.addEventListener('error', () => {
          if (!panel.contains(video)) return;
          releaseMediaWatchesWithin(panel);
          status.textContent = 'The saved video could not play.';
          source.hidden = false;
          panel.replaceChildren(status, source);
        }, { once: true });
        panel.replaceChildren(video);
        video.src = url;
      } catch (_) {
        status.textContent = 'Video could not be downloaded.';
        retry.textContent = 'Retry video';
        retry.hidden = source.hidden = false;
      } finally {
        busy = false;
      }
    }
    retry.addEventListener('click', () => void load(false));
    // Don't fetch offscreen clips or folded replies. Cached Library views
    // require explicit user input before acquiring anything from Reddit.
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      void load(hasCachedPostTab(thread.id));
    }, { rootMargin: '120px 0px' });
    observer.observe(panel);
    return panel;
  }

  function fillCommentParentPeek(peek, thread, parentId) {
    const parent = findComment(thread, parentId);
    peek.replaceChildren();
    appendLinkedText(peek, (parent ? readableComment(parent.body) : thread.body) || '(empty parent text)');
  }

  function renderComment(thread, comment, byParent, depth, flat = false, ancestors = new Set()) {
    const section = element('section', `comment depth-${Math.min(depth, 5)}`);
    section.dataset.commentId = comment.id;
    section.tabIndex = 0;
    section.setAttribute('aria-label', `Comment ${comment.id}`);
    const card = element('div', 'comment-card');
    const head = element('div', 'comment-head');
    const identity = element('span', 'comment-identity');
    identity.append(element('strong', '', comment.author || 'Comment'));
    if (comment.author_flair) identity.append(element('span', 'post-flair comment-flair', comment.author_flair));
    const stamp = commentTime(comment);
    if (stamp != null) {
      const time = element('time', 'small muted', new Date(stamp).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }));
      time.dateTime = new Date(stamp).toISOString();
      identity.append(time);
    }
    head.append(identity, element('span', '', Number.isInteger(comment.score) ? `${comment.score} points` : ''));
    const content = element('div', 'comment-content');
    const body = element('p', 'comment-body');
    const text = readableComment(comment.body);
    const brokenLink = /https:\/\/v\.redd\.it\/link(?=\s|$)/;
    const hasVideo = comment.video_url || text.includes('[Video unavailable offline]') || brokenLink.test(text);
    if (invoke && hasVideo && /^t3_[a-z0-9]+$/i.test(thread.id) && /^t1_[a-z0-9]+$/i.test(comment.id)) {
      const caption = text.replaceAll('[Video unavailable offline]', '').replace(brokenLink, '').trim();
      if (caption) {
        appendLinkedText(body, caption);
        content.append(body);
      }
      content.append(renderCommentVideo(thread, comment));
    } else {
      appendLinkedText(body, text);
      content.append(body);
    }
    const actions = element('div', 'comment-actions');
    const children = flat ? [] : (byParent.get(comment.id) || []);
    const collapse = element('button', '', children.length ? `− hide ${children.length} ${children.length === 1 ? 'reply' : 'replies'}` : 'no replies');
    collapse.type = 'button';
    collapse.dataset.testid = `collapse-${comment.id}`;
    collapse.disabled = children.length === 0;
    {
      const key = `${thread.id}:${comment.id}`;
      const expanded = !collapsedCommentIds.has(key);
      collapse.setAttribute('aria-expanded', String(expanded));
      if (!expanded) collapse.textContent = `+ show ${children.length} ${children.length === 1 ? 'reply' : 'replies'}`;
      collapse.addEventListener('click', (event) => {
        event.stopPropagation();
        const isExpanded = collapse.getAttribute('aria-expanded') === 'true';
        if (isExpanded) collapsedCommentIds.add(key);
        else collapsedCommentIds.delete(key);
        collapse.setAttribute('aria-expanded', String(!isExpanded));
        childList.hidden = isExpanded;
        const count = childList.children.length;
        collapse.disabled = count === 0;
        collapse.textContent = isExpanded ? `+ show ${count} ${count === 1 ? 'reply' : 'replies'}` : `− hide ${count} ${count === 1 ? 'reply' : 'replies'}`;
      });
    }
    actions.append(collapse);
    const focusedIds = focusedCommentIdsByThread.get(thread.id);
    if (!flat && invoke && Array.isArray(focusedIds) && focusedIds.includes(comment.id)) {
      actions.append(focusedReplyButton(thread.id, comment.id, children.length));
    }
    // A reply with a missing parent is mounted at the root until repair.
    if (!flat && (comment.source_parent_id || comment.parent_id) !== thread.id) {
      const parentButton = element('button', '', 'Preview parent');
      parentButton.type = 'button';
      parentButton.dataset.testid = `parent-${comment.id}`;
      parentButton.addEventListener('click', (event) => {
        event.stopPropagation();
        const current = section.querySelector(':scope > .comment-card > .parent-peek');
        if (current) { current.remove(); return; }
        const peek = element('div', 'parent-peek');
        const latest = threadCache.get(thread.id) || thread;
        fillCommentParentPeek(peek, latest, findComment(latest, comment.id)?.parent_id ?? comment.parent_id);
        peek.setAttribute('aria-label', 'Parent comment preview');
        head.after(peek);
      });
      actions.append(parentButton);
    }
    content.append(actions);
    const childList = element('div', 'children');
    childList.hidden = collapsedCommentIds.has(`${thread.id}:${comment.id}`);
    if (!flat && !ancestors.has(comment.id)) {
      const nextAncestors = new Set(ancestors);
      nextAncestors.add(comment.id);
      for (const child of children) childList.append(renderComment(thread, child, byParent, depth + 1, false, nextAncestors));
      collapse.dataset.childCount = String(children.length);
    }
    card.append(head, content);
    section.append(card, childList);
    section.addEventListener('click', (event) => {
      if (event.target.closest('button') || event.target.closest('.comment') !== section) return;
      explicitAnchorGeneration++;
      void focusAnchor(thread.id, comment.id, section);
    });
    section.addEventListener('focusin', (event) => {
      if (event.target !== section || restoringReaderFocus.has(section)) return;
      explicitAnchorGeneration++;
      void focusAnchor(thread.id, comment.id, section);
    });
    return section;
  }

  function focusedReplyButton(postId, commentId, count) {
    const reply = element('button', '', count ? 'Check for more replies' : 'Load replies');
    reply.type = 'button';
    reply.dataset.testid = `focused-replies-${commentId}`;
    reply.addEventListener('click', () => void fetchFocusedReplies(postId, commentId));
    return reply;
  }

  function reconcileFocusedReplyButtons(id, eligible) {
    if (activeId !== id) return;
    const discussion = ui.view.querySelector('#discussion-comments');
    for (const comment of discussion?.querySelectorAll('[data-comment-id]') || []) {
      const commentId = comment.dataset.commentId;
      const actions = comment.querySelector(':scope > .comment-card > .comment-content > .comment-actions');
      if (!actions) continue;
      const reply = actions.querySelector(`[data-testid="focused-replies-${CSS.escape(commentId)}"]`);
      if (eligible.includes(commentId)) {
        if (!reply) actions.insertBefore(focusedReplyButton(id, commentId, comment.querySelector(':scope > .children')?.childElementCount), actions.querySelector(`[data-testid="parent-${CSS.escape(commentId)}"]`));
      } else if (reply) {
        if (document.activeElement === reply) restoreReaderFocus(comment);
        if (reply.nextElementSibling?.dataset.testid === `focused-replies-status-${commentId}`) reply.nextElementSibling.remove();
        reply.remove();
      }
    }
    updateBranchAction(discussion);
  }

  async function fetchFocusedReplies(postId, commentId, fromHeader = false) {
    if (!fromHeader && commentDownloads.has(postId)) return;
    const initialThread = threadCache.get(postId) || (snapshot && snapshot.threads?.find((item) => item.id === postId));
    const visit = searchVisitGeneration;
    const operation = operationSequence;
    const mountedView = ui.view;
    const discussion = mountedView.querySelector('#discussion-comments');
    if (!initialThread || activeId !== postId || !ui.readerPanel || ui.readerPanel.hidden) return;
    const button = mountedView.querySelector(`[data-testid="focused-replies-${CSS.escape(commentId)}"]`);
    if (!discussion?.contains(button) || !invoke || discussionRefreshInFlight.has(postId) || focusedRepliesInFlight.has(postId)) return;
    let expectedRows = initialThread.comments;
    let expectedOwners = ownerGeneration(postId);
    const flight = {};
    focusedRepliesInFlight.set(postId, flight);
    updateBranchAction(discussion);
    const summary = discussion.querySelector('.discussion-refresh-status');
    const author = findComment(initialThread, commentId)?.author;
    const ownsDiscussion = () => searchVisitGeneration === visit && operationSequence === operation &&
      ownerGeneration(postId) === expectedOwners && activeId === postId &&
      !ui.readerPanel.hidden && !mountedView.hidden && discussion.isConnected && mountedView.contains(discussion) &&
      discussion.contains(button) && (threadCache.get(postId) || initialThread).comments === expectedRows;
    const showReplyStatus = (message, error = false) => {
      let status = button.nextElementSibling;
      if (status?.dataset.testid !== `focused-replies-status-${commentId}`) {
        status = element('span', 'small');
        status.dataset.testid = `focused-replies-status-${commentId}`;
        status.setAttribute('role', 'status');
        button.after(status);
      }
      status.classList.toggle('error', error);
      status.textContent = message;
      if (fromHeader && summary) {
        summary.hidden = false;
        summary.classList.toggle('error', error);
        summary.textContent = (author ? 'Replies to ' + author + ' · ' : '') + message;
      }
    };
    button.setAttribute('aria-disabled', 'true');
    showReplyStatus('Loading replies…');
    try {
      const page = await invoke('fetch_comment_page', { post_id: postId, comment_id: commentId });
      if (!ownsDiscussion()) return;
      const thread = threadCache.get(postId) || initialThread;
      if (!page || !page.thread || page.thread.id !== postId || !Array.isArray(page.thread.comments) || !Number.isSafeInteger(page.added) || page.added < 0) throw new Error('The reply page was invalid.');
      const commentIdPattern = /^t1_[A-Za-z0-9]{1,29}$/;
      const validId = (id) => typeof id === 'string' && commentIdPattern.test(id);
      const { missing, comments_status: commentsStatus } = page.thread;
      if (!Array.isArray(missing) || (commentsStatus != null && typeof commentsStatus !== 'string') || (commentsStatus === 'not_loaded' && page.thread.comments.length)) throw new Error('The reply page contained invalid discussion details.');
      const oldRows = expectedRows || [];
      const originals = new Map(oldRows.map((item) => [item.id, item]));
      const incomingRows = page.thread.comments;
      if (originals.size !== oldRows.length || !originals.has(commentId) ||
          incomingRows.length > 10000 || page.added > incomingRows.length - originals.size) {
        throw new Error('The reply page did not match the current discussion.');
      }
      const byId = new Map();
      const repairs = new Map();
      for (const item of incomingRows) {
        if (!item || !validId(item.id) || (item.parent_id !== postId && !validId(item.parent_id)) || typeof item.body !== 'string' ||
            (item.author != null && typeof item.author !== 'string') || (item.author_flair != null && typeof item.author_flair !== 'string') || byId.has(item.id) ||
            (item.source_parent_id != null && (item.parent_id !== postId || !validId(item.source_parent_id) || item.source_parent_id === item.id))) {
          throw new Error('The reply page contained invalid comments.');
        }
        byId.set(item.id, item);
        const old = originals.get(item.id);
        if (!old || (old.parent_id === item.parent_id && (old.source_parent_id ?? null) === (item.source_parent_id ?? null))) continue;
        // A replay can include a repair already persisted by an earlier call.
        // Authorize it from the mounted snapshot, never from a bare root edge
        // or a new provenance claim in the response.
        if (old.parent_id !== postId || !validId(old.source_parent_id) || originals.has(old.source_parent_id) ||
            old.source_parent_id !== item.parent_id || item.source_parent_id != null) {
          throw new Error('The reply page changed an existing comment.');
        }
        const repaired = { ...old, parent_id: item.parent_id };
        delete repaired.source_parent_id;
        repairs.set(item.id, repaired);
      }
      if ([...originals.keys()].some((id) => !byId.has(id))) throw new Error('The reply page omitted existing comments.');
      const missingSet = new Set(missing);
      if (missingSet.size !== missing.length || missing.some((id) => !validId(id) || byId.has(id))) throw new Error('The reply page contained invalid missing comments.');
      // Native appends the rows from this transaction after all persisted rows.
      // Previously persisted rows can belong to a different requested branch.
      const fresh = page.added ? incomingRows.slice(-page.added) : [];
      function reaches(id, ancestor) {
        const visited = new Set();
        while (id !== ancestor && byId.has(id) && visited.size < 128 && !visited.has(id)) {
          visited.add(id);
          id = byId.get(id).parent_id;
        }
        return id === ancestor;
      }
      if (fresh.some((item) => originals.has(item.id) || item.source_parent_id != null || !reaches(item.parent_id, commentId)) ||
          incomingRows.some((item) => byId.has(item.source_parent_id) || !reaches(item.id, postId))) {
        throw new Error('The reply page contained an invalid comment branch.');
      }
      const accepted = incomingRows.filter((item) => !originals.has(item.id));
      const rows = [...oldRows.map((item) => repairs.get(item.id) || item), ...accepted];
      const byParent = makeCommentTree({ ...thread, comments: rows });
      const nodes = new Map([...discussion.querySelectorAll('.comment')].map((node) => [node.dataset.commentId, node]));
      const rootList = discussion.querySelector('.comment-list');
      const childrenOf = (id) => id === postId ? rootList : nodes.get(id)?.querySelector(':scope > .children');
      const depthOf = (item) => {
        let depth = 0;
        for (let id = item.parent_id; id !== postId; id = byId.get(id).parent_id) depth++;
        return depth;
      };
      const movedDepths = new Map();
      for (const id of repairs.keys()) {
        const root = nodes.get(id);
        if (!root || root.parentElement !== rootList) throw new Error('A comment to repair is no longer mounted at the post.');
        for (const node of [root, ...root.querySelectorAll('.comment')]) {
          movedDepths.set(node, Math.min(depthOf(byId.get(node.dataset.commentId)), 5));
        }
      }
      // Render each unseen row off-DOM. Existing subtrees (including ones
      // being moved beneath an unseen parent) must never be rendered again.
      const emptyTree = new Map();
      for (const item of accepted) nodes.set(item.id, renderComment(thread, item, emptyTree, depthOf(item)));
      const affected = new Set([...accepted, ...repairs.values()].map((item) => item.parent_id));
      const staged = [...affected].map((id) => {
        const list = childrenOf(id);
        const siblings = byParent.get(id).map((item) => ({
          node: nodes.get(item.id), insert: !originals.has(item.id) || repairs.has(item.id),
        }));
        if (!list || siblings.some(({ node, insert }) => !node || (!insert && node.parentElement !== list))) {
          throw new Error('A reply parent or sibling is no longer mounted.');
        }
        return { list, siblings };
      });
      let active = document.activeElement;
      const scrollPosition = window.scrollY;
      advanceOwnerGeneration(postId);
      expectedOwners = ownerGeneration(postId);
      thread.comments = rows;
      expectedRows = thread.comments;
      thread.missing = missing;
      thread.comments_status = commentsStatus;
      if (snapshot?.threads) snapshot = { ...snapshot, threads: snapshot.threads.map((item) => item.id === postId ? thread : item) };
      updateDiscussionSummary(discussion, thread);
      updateThreadRowCommentCount(postId, thread);
      for (const { list, siblings } of staged) {
        let next = null;
        for (const { node, insert } of siblings.reverse()) {
          if (insert) list.insertBefore(node, next);
          next = node;
        }
      }
      for (const [id, item] of repairs) {
        const node = nodes.get(id);
        const peek = node.querySelector(':scope > .comment-card > .parent-peek');
        if (peek) {
          if (peek.contains(active)) active = node.querySelector(':scope > .comment-card [data-testid^="parent-"]') || node;
          fillCommentParentPeek(peek, thread, item.parent_id);
        }
      }
      for (const [node, depth] of movedDepths) {
        if (!node.classList.contains(`depth-${depth}`)) {
          for (let i = 0; i <= 5; i++) node.classList.remove(`depth-${i}`);
          node.classList.add(`depth-${depth}`);
        }
      }
      for (const parentId of affected) {
        if (parentId === postId) continue;
        const parentChildren = childrenOf(parentId);
        const collapse = nodes.get(parentId)?.querySelector(':scope > .comment-card .comment-actions > [data-testid^="collapse-"]');
        if (!parentChildren || !collapse) continue;
        const count = parentChildren.children.length;
        collapse.disabled = count === 0;
        collapse.dataset.childCount = String(count);
        const check = collapse.parentElement.querySelector('[data-testid^="focused-replies-"]');
        if (check) check.textContent = count ? 'Check for more replies' : 'Load replies';
        const collapsed = collapsedCommentIds.has(`${postId}:${parentId}`);
        collapse.textContent = `${collapsed ? '+' : '−'} ${collapsed ? 'show' : 'hide'} ${count} ${count === 1 ? 'reply' : 'replies'}`;
        collapse.setAttribute('aria-expanded', String(!collapsed));
        parentChildren.hidden = collapsed;
      }
      markBranchChecked(discussion, commentId);
      orderComments(discussion, thread);
      if (repairs.size || discussion.dataset.sorted) {
        if (discussion.contains(active)) {
          let target = active;
          for (let hidden = target.closest('.children[hidden]'); hidden; hidden = target.closest('.children[hidden]')) {
            target = hidden.parentElement.querySelector(':scope > .comment-card .comment-actions > [data-testid^="collapse-"]') || hidden.parentElement;
          }
          if (document.activeElement !== target) restoreReaderFocus(target);
        }
        window.scrollTo(0, scrollPosition);
      }
      showReplyStatus(accepted.length ? `Loaded ${accepted.length} ${accepted.length === 1 ? 'reply' : 'replies'}.` : 'No new replies were returned.');
      return accepted.length;
    } catch (error) {
      if (ownsDiscussion() && fromHeader && String(error).includes('Focused response had no usable descendants')) {
        // Reddit sometimes returns only unrelated comments. Keep rejecting
        // that page, but advance the batch. Manual retry remains available.
        markBranchChecked(discussion, commentId);
        showReplyStatus('No additional replies available.');
        return 0;
      }
      if (ownsDiscussion()) showReplyStatus(`Could not load replies: ${explainError(error)}`, true);
    } finally {
      if (focusedRepliesInFlight.get(postId) === flight) {
        focusedRepliesInFlight.delete(postId);
        if (discussion.isConnected) {
          const heldFocus = document.activeElement === discussion.querySelector('.next-branch');
          updateBranchAction(discussion);
          if (heldFocus && discussion.querySelector('.next-branch')?.hidden) {
            discussion.querySelector('.discussion-refresh')?.focus({ preventScroll: true });
          }
        }
        if (button.isConnected) {
          button.removeAttribute('aria-disabled');
          if (!ownsDiscussion() && button.nextElementSibling?.dataset.testid === `focused-replies-status-${commentId}`) {
            button.nextElementSibling.remove();
          }
        }
      }
    }
  }

  function currentThread() {
    return activeId ? threadCache.get(activeId) || (snapshot && (snapshot.threads || []).find((thread) => thread.id === activeId)) : null;
  }

  function localAssetUrl(value) {
    try {
      const url = new URL(value);
      if (url.protocol === 'asset:' && url.hostname === 'localhost' && !url.username && !url.password) return url.href;
      if (url.protocol === 'http:' && url.hostname === '127.0.0.1' && url.port &&
          Number(url.port) >= 1 && Number(url.port) <= 65535 && !url.username && !url.password &&
          !url.search && !url.hash && /^\/[0-9a-f]{64}\/t3_[A-Za-z0-9_]+\/[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(url.pathname)) return url.href;
      if ((url.protocol === 'http:' || url.protocol === 'https:') && url.hostname === 'asset.localhost' && !url.port && !url.username && !url.password) return url.href;
    } catch (_) { /* Reject malformed and non-local asset URLs. */ }
    return null;
  }

  function renderMedia(threadId, options = {}) {
    const assets = mediaByThread.get(threadId) || [];
    const thread = threadCache.get(threadId) || (snapshot && (snapshot.threads || []).find((item) => item.id === threadId));
    const sourceUrl = thread && isExternalWebLink(thread.link_url) ? thread.link_url : '';
    const section = element('section', 'media-section');
    let content = section;
    if (options.collapsible !== false) {
      const details = element('details', 'media-details');
      details.open = preferences.mediaPresentation === 'inline';
      details.append(element('summary', '', `Local media · ${assets.length}`));
      section.append(details);
      content = details;
    } else if (!options.inline) {
      section.append(element('h2', 'comments-header', `Local media · ${assets.length}`));
    }
    if (!assets.length) {
      content.append(element('p', 'muted comment-note', 'No media was found in this post.'));
      return section;
    }
    const grid = element('div', 'media-grid');
    for (const asset of assets) {
      const url = localAssetUrl(asset && asset.url);
      const kind = asset && asset.kind;
      const name = String((asset && asset.name) || 'Media').slice(0, 200);
      const singleInlineAsset = options.inline === true && assets.length === 1;
      const card = element('figure', options.inline ? 'media-card inline-media-card' : 'media-card');
      const failure = element('p', 'small muted media-error', 'This local media file could not be opened.');
      failure.hidden = true;
      retryMediaControl(threadId, failure);
      if (!singleInlineAsset) card.append(element('figcaption', '', name));
      if (!url) {
        card.append(element('p', 'small muted', 'Local media address is invalid or unsupported.'));
      } else if (kind === 'image') {
        const image = document.createElement('img');
        image.src = url;
        image.alt = singleInlineAsset ? 'Local image' : name;
        image.loading = 'lazy';
        image.addEventListener('error', () => { invalidateThreadMedia(threadId); failure.hidden = false; });
        card.append(image);
      } else if (kind === 'video' || kind === 'audio') {
        const player = document.createElement(kind);
        player.controls = true;
        player.preload = 'none';
        player.src = url;
        if (kind === 'video' && asset && typeof asset.poster === 'string') {
          const poster = localAssetUrl(asset.poster);
          if (poster) {
            player.poster = poster;
            const posterImage = new Image();
            posterImage.onload = () => {
              if (posterImage.naturalHeight > posterImage.naturalWidth) {
                player.classList.add('portrait-video');
                player.style.aspectRatio = `${posterImage.naturalWidth} / ${posterImage.naturalHeight}`;
              }
            };
            posterImage.src = poster;
          }
        }
        if (kind === 'video') {
          player.addEventListener('loadedmetadata', () => {
            if (player.videoHeight > player.videoWidth) {
              player.classList.add('portrait-video');
              player.style.aspectRatio = `${player.videoWidth} / ${player.videoHeight}`;
            }
          });
        }
        player.setAttribute('aria-label', singleInlineAsset ? `Local ${kind} player` : name);
        installPlaybackTelemetry(player);
        if (options.watch !== false) installMediaWatchTracking(player, threadId, name);
        player.addEventListener('error', () => { invalidateThreadMedia(threadId); failure.hidden = false; });
        card.append(player);
      } else {
        card.append(element('p', 'small muted', 'Unsupported local media type.'));
      }
      if (sourceUrl && ['image', 'video', 'audio'].includes(kind)) {
        const openSource = element('button', 'link-button open-web-link', 'Open original link');
        openSource.type = 'button';
        openSource.setAttribute('aria-label', `Open original link for ${thread.title}`);
        openSource.addEventListener('click', event => void openWebLink(sourceUrl, event.shiftKey));
        card.append(openSource);
      }
      if (url && (kind === 'image' || kind === 'video' || kind === 'audio')) card.append(failure);
      grid.append(card);
    }
    content.append(grid);
    if (thread && !['linked', 'linked_bookmark'].includes(thread.source) &&
        assets.some(asset => localAssetUrl(asset?.url))) {
      content.append(mediaSaveButton(threadId));
    }
    return section;
  }

  function restoreReaderFocus(target) {
    // Replacing a DOM node is not a new reading-position choice.
    restoringReaderFocus.add(target);
    try {
      target.focus({ preventScroll: true });
    } finally {
      restoringReaderFocus.delete(target);
    }
  }

  function replaceDiscussion(thread, previous, keepMarker) {
    const marked = keepMarker && previous?.querySelector('.comment.anchor-target')?.dataset.commentId;
    const discussion = renderDiscussion(thread);
    if (marked) discussion.querySelector(`[data-comment-id="${CSS.escape(marked)}"]`)?.classList.add('anchor-target');
    return discussion;
  }

  // Use the active, flair-filtered ordering. The index never clones feed
  // cards, media, or event listeners and never fetches while filtering.
  let readingFeed = [], readingSource = '', readingMatch = [], readingPage = 0;
  let indexRevision = 0, renderedRevision = -1;
  const indexSize = 40;

  function setReadingFeed(threads, source) {
    if (source !== readingSource) {
      $('#index-filter').value = '';
      readingPage = 0;
    }
    readingSource = source;
    readingFeed = threads;
    indexRevision++;
    if (!ui.readerPanel.hidden) syncReadingIndex();
  }

  function indexMatches() {
    const term = $('#index-filter').value.trim().toLowerCase();
    return term ? readingFeed.filter(t => (t.title + ' r/' + t.subreddit).toLowerCase().includes(term)) : readingFeed;
  }

  function renderIndexPage() {
    const rows = $('#index-rows');
    const fragment = document.createDocumentFragment();
    const start = readingPage * indexSize;
    function pageButton(text, offset) {
      return actionButton(text, () => {
        readingPage += offset;
        renderIndexPage();
        rows.querySelector('.index-post')?.focus({preventScroll:true});
      }, 'index-page');
    }
    if (!readingMatch.length) fragment.append(element('p', 'muted', 'No matching posts in this feed.'));
    if (readingPage) fragment.append(pageButton('Previous posts', -1));
    for (const t of readingMatch.slice(start, start + indexSize)) {
      const row = actionButton('', () => readFromFeed(t.id), 'index-post');
      row.dataset.post = t.id;
      row.append(element('span', '', t.title), element('small', '', 'r/' + t.subreddit +
        (Number.isSafeInteger(t.comment_count) ? ' · ' + t.comment_count + (t.comment_count === 1 ? ' comment' : ' comments') : '')));
      if (t.id === activeId) row.setAttribute('aria-current', 'page');
      fragment.append(row);
    }
    if (start + indexSize < readingMatch.length) fragment.append(pageButton('Next posts', 1));
    rows.replaceChildren(fragment);
    rows.scrollTop = 0;
    renderedRevision = indexRevision;
  }

  function syncReadingIndex(refilter = false) {
    const panel = $('#reading-index'), toggle = $('#reading-index-toggle');
    $('#find-replies').disabled = ui.view.hidden;
    if (ui.view.hidden || $('#reply-search').dataset.thread !== activeId) closeReplySearch();
    const available = !ui.view.hidden && !ui.list.inert && readingFeed.some(t => t.id === activeId);
    toggle.hidden = $('.reading-stepper').hidden = !available;
    $('#jump-comments').disabled = $('#jump-post').disabled = ui.view.hidden;
    const wide = ui.readerPanel.clientWidth >= 860;
    const show = available && !document.body.classList.contains('focus-reading') &&
      (wide ? preferences.showPostIndex !== false : ui.readerPanel.classList.contains('index-open'));
    panel.hidden = !show;
    toggle.setAttribute('aria-pressed', String(show));
    if (!available) return;
    if (refilter || renderedRevision !== indexRevision) readingMatch = indexMatches();
    const position = readingMatch.findIndex(t => t.id === activeId);
    const page = Math.floor(Math.max(0, position) / indexSize);
    $('#previous-post').disabled = position <= 0;
    $('#next-post').disabled = position < 0 || position + 1 >= readingMatch.length;
    $('#post-position').textContent = position < 0 ? readingMatch.length + ' found' : (position + 1) + ' / ' + readingMatch.length;
    if (!show) return;
    $('#index-title').textContent = ui.currentSubreddit.textContent;
    if (refilter || renderedRevision !== indexRevision || page !== readingPage) {
      readingPage = page;
      renderIndexPage();
    }
    const rows = $('#index-rows');
    const current = rows.querySelector('[aria-current]');
    const next = rows.querySelector('[data-post="' + CSS.escape(activeId) + '"]');
    if (current && current !== next) current.removeAttribute('aria-current');
    if (next) {
      next.setAttribute('aria-current', 'page');
      if (next.offsetTop < rows.scrollTop || next.offsetTop + next.offsetHeight > rows.scrollTop + rows.clientHeight) {
        rows.scrollTop = Math.max(0, next.offsetTop - rows.clientHeight / 3);
      }
    }
  }

  function readFromFeed(id) {
    if (!id || ui.list.inert || !readingFeed.some(t => t.id === id)) return;
    ui.readerPanel.classList.remove('index-open');
    if (id !== activeId) void selectThread(id, id);
    syncReadingIndex();
    ui.view.focus({preventScroll:true});
  }

  function stepPost(delta) {
    if ($('.reading-stepper').hidden) return;
    const position = readingMatch.findIndex(t => t.id === activeId);
    if (position >= 0) readFromFeed(readingMatch[position + delta]?.id);
  }

  function closeReplySearch() {
    const form = $('#reply-search');
    if (form.hidden) return;
    form.hidden = true;
    $('#find-replies').setAttribute('aria-expanded', 'false');
    $('#reply-query').value = '';
    ui.view.querySelector('.reply-match')?.classList.remove('reply-match');
  }

  function setupReplySearch() {
    const form = $('#reply-search'), field = $('#reply-query'), toggle = $('#find-replies');
    let rows = [], matches = [], position = -1;
    function showMatch() {
      ui.view.querySelector('.reply-match')?.classList.remove('reply-match');
      const current = matches[position];
      $('#reply-count').textContent = current ? (position + 1) + ' / ' + matches.length :
        field.value.trim() ? 'No matches' : '';
      $('#reply-next').disabled = $('#reply-prev').disabled = !current;
      if (!current) return;
      // Reuse the normal disclosure so keyboard and pointer state stay in sync.
      for (let parent = current.parentElement; parent && parent !== ui.view; parent = parent.parentElement) {
        if (parent.matches('.children[hidden]')) {
          parent.parentElement.querySelector(':scope > .comment-card button[aria-expanded]')?.click();
        }
      }
      const card = current.querySelector(':scope > .comment-card');
      card.classList.add('reply-match');
      card.scrollIntoView({block:'center'});
    }
    function search() {
      const query = field.value.trim().toLowerCase();
      matches = query ? rows.filter(row => row.text.includes(query)).map(row => row.item) : [];
      position = matches.length ? 0 : -1;
      showMatch();
    }
    function index() {
      rows = Array.from(ui.view.querySelectorAll('.comment'), item => {
        const card = item.querySelector(':scope > .comment-card');
        const author = card.querySelector('.comment-identity')?.textContent || '';
        const body = card.querySelector('.comment-body')?.textContent || '';
        return {item, text:(author + ' ' + body).toLowerCase()};
      });
      search();
    }
    function advance(step) {
      if (!matches.length) return;
      position = (position + step + matches.length) % matches.length;
      showMatch();
    }
    toggle.addEventListener('click', () => {
      if (!form.hidden) { closeReplySearch(); return; }
      toggle.setAttribute('aria-expanded', 'true');
      form.hidden = false;
      form.dataset.thread = activeId;
      index();
      field.focus();
    });
    $('#reply-close').addEventListener('click', () => { closeReplySearch(); toggle.focus(); });
    form.addEventListener('submit', event => { event.preventDefault(); advance(1); });
    $('#reply-prev').addEventListener('click', () => advance(-1));
    field.addEventListener('input', search);
    field.addEventListener('keydown', event => {
      if (event.key === 'Escape') { event.preventDefault(); closeReplySearch(); toggle.focus(); }
      if (event.key === 'Enter' && event.shiftKey) { event.preventDefault(); advance(-1); }
    });
    new MutationObserver(records => {
      if (form.hidden) { rows = []; matches = []; return; }
      if (records.some(r => [...r.addedNodes, ...r.removedNodes].some(n =>
        n.nodeType === 1 && n.matches('.comment, .discussion-comments, .comment-list')))) index();
    }).observe(ui.view, {childList:true, subtree:true});
  }

  function setReadingFocus(focus) {
    const button = $('#focus-reading');
    const anchor = ui.view.querySelector('.comment.anchor-target > .comment-card') || ui.view;
    const before = anchor.getBoundingClientRect().top;
    document.body.classList.toggle('focus-reading', focus);
    button.setAttribute('aria-pressed', String(focus));
    button.textContent = focus ? 'Exit focus' : 'Focus';
    button.title = focus ? 'Restore the workspace' : 'Hide tabs, communities and search';
    syncReadingIndex();
    if (window.scrollY > 0) window.scrollBy(0, anchor.getBoundingClientRect().top - before);
  }

  function setupReadingControls() {
    setupReplySearch();
    $('#focus-reading').addEventListener('click', () => setReadingFocus(!document.body.classList.contains('focus-reading')));
    ui.view.addEventListener('focusin', e => {
      if (!e.target.matches('button, input, select, summary, a')) return;
      const top = $('.reading-bar').getBoundingClientRect().bottom;
      if (e.target.getBoundingClientRect().top < top) e.target.scrollIntoView({block:'center'});
    });
    $('#reading-back').addEventListener('click', returnToPostList);
    $('#previous-post').addEventListener('click', () => stepPost(-1));
    $('#next-post').addEventListener('click', () => stepPost(1));
    $('#reading-index-toggle').addEventListener('click', () => {
      if (ui.readerPanel.clientWidth >= 860) {
        preferences.showPostIndex = $('#reading-index').hidden;
        savePreferences();
      } else ui.readerPanel.classList.toggle('index-open');
      if (!$('#reading-index').hidden) $('#index-filter').value = '';
      syncReadingIndex(true);
      if (!$('#reading-index').hidden && ui.readerPanel.clientWidth < 860) window.scrollTo(0, 0);
    });
    $('#index-filter').addEventListener('input', () => syncReadingIndex(true));
    $('#index-filter').addEventListener('keydown', e => {
      if (e.key === 'Enter' && readingMatch.length) readFromFeed(readingMatch[0].id);
      if (e.key === 'Escape') {
        e.preventDefault();
        $('#index-filter').value = '';
        syncReadingIndex(true);
        ui.view.focus({preventScroll:true});
      }
    });
    for (const [id, selector] of [['jump-post', 'h1'], ['jump-comments', '#discussion-comments']]) {
      $('#' + id).addEventListener('click', () => {
        const destination = ui.view.querySelector(selector);
        if (!destination) return;
        destination.tabIndex = -1;
        destination.focus({preventScroll:true});
        destination.scrollIntoView({block:'start'});
      });
    }
    let lastWidth = 0;
    new ResizeObserver(() => {
      if (lastWidth === ui.readerPanel.clientWidth) return;
      lastWidth = ui.readerPanel.clientWidth;
      if (lastWidth) syncReadingIndex();
    }).observe(ui.readerPanel);
    new ResizeObserver(entries => {
      document.documentElement.style.setProperty('--reading-bar-height', entries[0].target.offsetHeight + 'px');
    }).observe($('.reading-bar'));
  }

  function openThread(thread, anchor = null, sharedAnchor = false) {
    const focusedComment = ui.view.contains(document.activeElement) ? document.activeElement.closest('.comment')?.dataset.commentId : null;
    ui.state.hidden = true;
    ui.view.hidden = false;
    syncReadingIndex();
    releaseMediaWatchesWithin(ui.view);
    const previousDiscussion = ui.view.querySelector('#discussion-comments');
    ui.view.replaceChildren();
    const topline = element('div', 'thread-topline');
    topline.append(subredditLink(thread.subreddit));
    if (thread.flair) topline.append(flairButton(thread.flair));
    const copy = element('button', 'link-button copy-thread-link', 'Copy thread link');
    copy.type = 'button';
    copy.addEventListener('click', () => void copyThreadLink(thread));
    const original = element('a', 'original-thread-link', 'Open on Reddit');
    original.href = threadPermalink(thread);
    original.addEventListener('click', (event) => { event.preventDefault(); void openWebLink(original.href, event.shiftKey); });
    topline.append(copy, original);
    ui.view.append(topline, element('h1', '', thread.title));
    const actions = element('div', 'reading-actions');
    actions.append(renderReaderLibraryActions(thread));
    ui.view.append(actions);
    if (isSubredditListingThread(thread)) {
      if (returnMap?.id === thread.id) {
        const saved = returnMap;
        topline.append(actionButton('Back to map', () =>
          showConnections(saved.kind, saved.key, saved.page, communityIndex(), saved.trail, saved.view), 'link-button'));
      }
      topline.append(actionButton('Connections', () => showConnections('post', thread.id), 'link-button'));
    }
    if (isExternalWebLink(thread.link_url)) {
      const links = element('div', 'feed-tools reader-link-tools');
      const externalClip = /\bgoal[ -]?clip\b/i.test(thread.flair || '') && !mediaHintsByThread.has(thread.id);
      links.append(actionButton((externalClip ? 'Watch clip on ' : 'Open ') + safeDomain(thread.link_url), event => void openWebLink(thread.link_url, event.shiftKey), 'link-button'),
        chooseLinkButton(thread.link_url));
      actions.append(links);
    }
    const body = element('p', 'thread-body');
    appendLinkedText(body, thread.body);
    if (thread.body) ui.view.append(body);
    ui.view.append(element('div', 'reader-media-slot'));
    reconcileArticleSlot(thread);
    refreshReaderMedia(thread.id);
    ui.view.append(replaceDiscussion(thread, previousDiscussion, !anchor && previousDiscussion?.dataset.threadId === thread.id));
    if (focusedComment && !ui.readerPanel.hidden) {
      // Do not refocus an old comment when the caller supplied a new position.
      const target = anchor ? null : ui.view.querySelector(`[data-comment-id="${CSS.escape(focusedComment)}"]`);
      restoreReaderFocus(target?.getClientRects().length ? target : ui.view);
    }
    if (anchor) explicitAnchorGeneration++;
    const anchorGeneration = explicitAnchorGeneration;
    const visit = searchVisitGeneration;
    const operation = operationSequence;
    if (sharedAnchor && anchor === thread.id) ui.view.focus({ preventScroll: true });
    const focusAtSchedule = document.activeElement;
    if (anchor && anchor !== thread.id) requestAnimationFrame(() => {
      if (ui.readerPanel.hidden || ui.view.hidden || activeId !== thread.id || visit !== searchVisitGeneration ||
          operation !== operationSequence || anchorGeneration !== explicitAnchorGeneration) return;
      // The user can reach a control before the deferred anchor scroll runs.
      // Do not move focus in the middle of its keyboard or pointer activation.
      const focused = document.activeElement;
      if (focused !== focusAtSchedule && focused?.matches('button, input, select, textarea, a, summary, [contenteditable="true"]')) return;
      // Discussion refresh can replace the comment section within the same visit.
      const selector = `[data-comment-id="${CSS.escape(anchor)}"]`;
      let target = ui.view.querySelector(selector);
      if (sharedAnchor && !target?.getClientRects().length) {
        const current = currentThread();
        const section = ui.view.querySelector('#discussion-comments');
        if (section && current && findComment(current, anchor)) {
          expandCommentAncestors(current, anchor);
          section.replaceWith(renderDiscussion(current));
          target = ui.view.querySelector(selector);
        }
        if (!target?.getClientRects().length) {
          ui.view.focus({ preventScroll: true });
          void focusAnchor(thread.id, thread.id, null);
          return;
        }
      }
      if (target?.getClientRects().length) {
        target.classList.add('anchor-target');
        target.scrollIntoView({ block: 'center', behavior: 'auto' });
        if (target.matches('.comment')) target.focus({ preventScroll: true });
      }
    });
  }

  function renderReaderLibraryActions(thread) {
    const wrap = element('div', 'reader-library-actions');
    const saved = libraryState.items.some((item) => item.id === thread.id && item.kind === 'post');
    const save = element('button', 'button primary save-post-button', saved ? 'Saved to Library' : 'Save post');
    save.id = 'save-post-button';
    save.type = 'button';
    save.setAttribute('aria-pressed', String(saved));
    save.addEventListener('click', () => { if (saved) post.open = !post.open; else void saveCurrentPost(); });
    wrap.append(save);
    const post = element('details', 'reader-save-panel');
    const summary = element('summary', '', 'Save options');
    post.append(summary);
    const postFields = element('div', 'reader-save-fields');
    const collectionLabel = element('label', '', 'Collection');
    const collection = element('input', 'select-control');
    collection.id = 'save-post-collection';
    collection.value = libraryState.items.find((item) => item.id === thread.id && item.kind === 'post')?.collection || 'Saved';
    collectionLabel.append(collection);
    const foreverLabel = element('label', 'checkbox-label');
    const forever = document.createElement('input');
    forever.id = 'save-post-forever';
    forever.type = 'checkbox';
    const existingPost = libraryState.items.find((item) => item.id === thread.id && item.kind === 'post');
    forever.checked = existingPost ? Boolean(existingPost.keep_forever) : true;
    foreverLabel.append(forever, document.createTextNode('Keep offline until I remove it'));
    const saveStatus = element('p', 'small muted');
    saveStatus.id = 'save-post-status';
    saveStatus.setAttribute('role', 'status');
    saveStatus.setAttribute('aria-live', 'polite');
    postFields.append(element('p', 'small muted', 'Saves this post, its comments and media for offline reading.'), collectionLabel, foreverLabel);
    const update = element('button', 'button secondary', 'Save with these options');
    update.type = 'button';
    update.addEventListener('click', () => void saveCurrentPost());
    postFields.append(update);
    if (saved) {
      const remove = element('button', 'link-button', 'Remove from Library');
      remove.type = 'button';
      remove.addEventListener('click', async () => { await removeLibraryItem(thread.id); if (activeId === thread.id) ui.view.querySelector('.reader-library-actions')?.replaceWith(renderReaderLibraryActions(thread)); });
      postFields.append(remove);
    }
    post.append(postFields);
    wrap.append(post);

    const saveLink = element('button', 'button secondary', 'Save article or link separately…');
    saveLink.id = 'reader-save-link';
    saveLink.type = 'button';
    saveLink.addEventListener('click', () => openLibraryLinkForm(thread));
    if (isExternalWebLink(thread.link_url)) postFields.append(saveLink);
    wrap.append(saveStatus);
    return wrap;
  }

  function refreshReaderMedia(id) {
    if (activeId !== id) return;
    const slot = ui.view.querySelector('.reader-media-slot');
    if (!slot) return;
    releaseMediaWatchesWithin(slot);
    slot.replaceChildren();
    if ((mediaByThread.get(id) || []).length) { slot.append(renderMedia(id, { collapsible: false, inline: true })); return; }
    const hint = mediaHintsByThread.get(id);
    if (!hint) return;
    const state = readerMediaStates.get(id);
    const label = { image: 'image', video: 'video', audio: 'audio' }[hint.kind] || 'media';
    const panel = element('div', 'reader-media-pending');
    const button = element('button', 'button secondary', state?.loading ? `Loading ${label}…` : `Load ${label}`);
    button.type = 'button';
    button.disabled = Boolean(state?.loading);
    button.addEventListener('click', () => void loadReaderMedia(id));
    panel.append(button, mediaSaveButton(id));
    if (state?.error) panel.append(element('p', 'small error-text', state.error));
    slot.append(panel);
  }

  async function loadReaderMedia(id) {
    if (readerMediaStates.get(id)?.loading) return;
    readerMediaStates.set(id, { loading: true });
    refreshReaderMedia(id);
    try {
      await getThreadDownload(id);
      readerMediaStates.delete(id);
    } catch (error) { readerMediaStates.set(id, { error: `Could not load media. ${explainError(error)}` }); }
    refreshReaderMedia(id);
  }

  // The persisted tab list, including inactive tabs, is shared with CLI writers.
  let sentTabs = null;
  function syncOpenPosts() {
    if (!nativeInvoke) return;
    const ids = preferences.postTabs.map(tab => tab.id);
    const key = JSON.stringify(ids);
    if (sentTabs === key) return;
    sentTabs = key;
    tabSync = tabSync.then(() => nativeInvoke('set_open_posts', { ids })).catch(error => {
      if (sentTabs !== key) return;
      sentTabs = null;
      toast(`Could not protect open posts. ${explainError(error)}`);
    });
  }

  function renderPostTabs() {
    syncOpenPosts();
    const focusedLabel = ui.postTabs.contains(document.activeElement) ? document.activeElement.getAttribute('aria-label') : null;
    ui.postTabs.replaceChildren();
    $('#tab-reader').hidden = preferences.postTabs.length > 0;
    ui.postTabs.hidden = !browseDraftOpen && preferences.postTabs.length === 0;
    for (const tab of preferences.postTabs) {
      const thread = threadCache.get(tab.id);
      const title = thread ? thread.title : tab.id;
      const unavailable = unavailableThreadIds.has(tab.id);
      const item = element('div', 'post-tab');
      const selected = !ui.readerPanel.hidden && !browseDraftOpen && tab.id === activeId;
      item.classList.toggle('active', selected);
      item.setAttribute('role', 'presentation');
      const open = element('button', `post-tab-open${unavailable ? ' unavailable' : ''}`, unavailable ? `${title} · not cached` : title);
      open.type = 'button';
      open.setAttribute('role', 'tab');
      open.setAttribute('aria-controls', 'reader-panel');
      open.setAttribute('aria-selected', String(selected));
      open.tabIndex = selected ? 0 : -1;
      open.setAttribute('aria-label', `Open ${title}${thread ? ` from r/${thread.subreddit}` : ''}`);
      open.addEventListener('click', () => void selectThread(tab.id, tab.anchor || tab.id, true, 'restore'));
      open.addEventListener('keydown', (event) => {
        const tabs = [...document.querySelectorAll('.reader-tabs [role="tab"]')].filter((tab) => !tab.hidden);
        const index = tabs.indexOf(open);
        const next = event.key === 'ArrowRight' ? Math.min(tabs.length - 1, index + 1)
          : event.key === 'ArrowLeft' ? Math.max(0, index - 1)
            : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
        if (next < 0) return;
        event.preventDefault();
        tabs[next].focus();
        tabs[next].scrollIntoView({ block: 'nearest', inline: 'nearest' });
        tabs[next].click();
      });
      const close = element('button', 'post-tab-close', '×');
      close.type = 'button';
      close.setAttribute('aria-label', `Close ${title}`);
      close.addEventListener('click', (event) => { event.stopPropagation(); closePostTab(tab.id); });
      item.append(open, close);
      ui.postTabs.append(item);
    }
    if (browseDraftOpen) {
      const item = element('div', 'post-tab post-tab-draft active');
      item.setAttribute('role', 'presentation');
      const open = element('button', 'post-tab-open', 'New subreddit search');
      open.type = 'button';
      open.setAttribute('role', 'tab');
      open.setAttribute('aria-controls', 'browse-panel');
      open.setAttribute('aria-selected', 'true');
      open.setAttribute('aria-label', 'Open new subreddit search tab');
      open.tabIndex = 0;
      open.addEventListener('click', openBrowseDraftTab);
      open.addEventListener('keydown', (event) => {
        const tabs = [...document.querySelectorAll('.reader-tabs [role="tab"]')].filter((tab) => !tab.hidden);
        const index = tabs.indexOf(open);
        const next = event.key === 'ArrowRight' ? Math.min(tabs.length - 1, index + 1)
          : event.key === 'ArrowLeft' ? Math.max(0, index - 1)
            : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
        if (next < 0) return;
        event.preventDefault();
        tabs[next].focus();
        tabs[next].scrollIntoView({ block: 'nearest', inline: 'nearest' });
        tabs[next].click();
      });
      const close = element('button', 'post-tab-close', '×');
      close.type = 'button';
      close.setAttribute('aria-label', 'Close new subreddit search tab');
      close.addEventListener('click', closeBrowseDraftTab);
      item.append(open, close);
      ui.postTabs.append(item);
    }
    if (focusedLabel) {
      [...ui.postTabs.querySelectorAll('button')].find((button) => button.getAttribute('aria-label') === focusedLabel)?.focus({ preventScroll: true });
    }
  }

  function openBrowseDraftTab() {
    browseDraftOpen = true;
    setTab('browse');
    renderPostTabs();
    ui.input.focus();
    ui.input.select();
  }

  function closeBrowseDraftTab() {
    if (!browseDraftOpen) return;
    browseDraftOpen = false;
    renderPostTabs();
    setTab('browse');
    ui.newBrowseTab.focus();
  }

  function dispatchTabShortcut(action, origin) {
    const now = performance.now();
    if (action === lastTabShortcut.action && origin !== lastTabShortcut.origin && now - lastTabShortcut.at < 150) return;
    lastTabShortcut = { action, origin, at: now };
    if (action === 'new') openBrowseDraftTab();
    else if (action === 'close') handleCloseActivePostTab();
  }

  function ensurePostTab(thread, anchor, { cachedOnly = false, activate = true } = {}) {
    let tab = preferences.postTabs.find((item) => item.id === thread.id);
    if (!tab) {
      tab = { id: thread.id, anchor: anchor || thread.id, cachedOnly };
      preferences.postTabs.push(tab);
    } else if (activate) {
      tab.anchor = anchor || tab.anchor || thread.id;
      tab.cachedOnly = cachedOnly;
    }
    if (activate) preferences.activePostId = thread.id;
    savePreferences();
    renderPostTabs();
  }

  function closePostTab(id) {
    const index = preferences.postTabs.findIndex((tab) => tab.id === id);
    if (index < 0) return;
    preferences.postTabs.splice(index, 1);
    const wasActive = activeId === id;
    if (wasActive) {
      operationSequence++;
      pendingId = null;
      activeId = null;
      articleVisit = null;
      const next = preferences.postTabs[Math.min(index, preferences.postTabs.length - 1)];
      preferences.activePostId = next ? next.id : null;
      pendingAnchor = null;
    } else if (preferences.activePostId === id) {
      preferences.activePostId = activeId;
    }
    savePreferences();
    renderPostTabs();
    if (wasActive) {
      if (preferences.activePostId) {
        const next = preferences.postTabs.find((tab) => tab.id === preferences.activePostId);
        if (next) void selectThread(next.id, next.anchor || next.id, true, 'restore');
      } else {
        setReaderMessage('No post tabs are open. Choose a post from the Subreddits & posts tab.');
        setTab('browse');
      }
    }
  }

  function acceptThreadDownload(result, id, requestOwners, { allowNotLoaded = false, updateListings = true, fetchPreviews = true, preserveDiscussion = false, refreshing = false } = {}) {
    let thread = validateThreadDownload(result, id, { allowNotLoaded });
    const focusedIds = result.snapshot.focused_comment_ids;
    if (preserveDiscussion && threadCache.has(id)) {
      // Keep the discussion object shared with the mounted reader while adopting
      // media metadata from a response whose source revision was checked.
      const current = threadCache.get(id);
      for (const key of ['source', 'permalink', 'link_url', 'media_urls']) current[key] = thread[key];
      thread = current;
    }
    // Only explicit owner lists count. A read during a discussion refresh is
    // not authoritative; once that refresh commits, its generation fences late reads.
    if (Array.isArray(focusedIds) && ownerGeneration(id) === requestOwners &&
        (refreshing || !discussionRefreshInFlight.has(id))) {
      setFocusedOwners(id, focusedIds, preserveDiscussion, !preserveDiscussion);
    } else if (refreshing) {
      // Even if Keep forever fenced the owner list, the newly committed
      // comments must fence reads that captured the previous discussion.
      advanceOwnerGeneration(id);
    }
    const mergedThreads = new Map((snapshot && Array.isArray(snapshot.threads) ? snapshot.threads : []).map((item) => [item.id, item]));
    for (const returned of result.snapshot.threads) mergedThreads.set(returned.id, returned.id === id ? thread : (threadCache.get(returned.id) || returned));
    snapshot = mergeSnapshot(result.snapshot, { threads: [...mergedThreads.values()] });
    threadCache.set(id, thread);
    window.communityDirectory.observe([thread]);
    loadedThreadIds.add(id);
    unavailableThreadIds.delete(id);
    if (updateListings) {
      for (const [subreddit, listing] of listingBySubreddit) {
        listingBySubreddit.set(subreddit, listing.map((item) => item.id === id ? thread : item));
      }
    }
    refreshDiagnostics(snapshot);
    renderPostTabs();
    if (fetchPreviews) requestLinkPreviews(result.snapshot.threads);
    return thread;
  }

  function mergeSnapshot(incoming, overrides = {}) {
    const { ...snapshotOverrides } = overrides;
    const mergedHints = new Map(mediaHintsByThread);
    for (const thread of Array.isArray(incoming && incoming.threads) ? incoming.threads : []) mergedHints.delete(thread.id);
    const incomingHints = incoming && incoming.media_hints && typeof incoming.media_hints === 'object' ? incoming.media_hints : {};
    for (const [id, hint] of Object.entries(incomingHints)) {
      if (hint && ['video', 'image', 'audio', 'media'].includes(hint.kind) && Number.isFinite(Number(hint.count))) {
        mergedHints.set(id, { kind: hint.kind, count: Math.max(0, Number(hint.count)) });
      }
    }
    mediaHintsByThread.clear();
    for (const [id, hint] of mergedHints) mediaHintsByThread.set(id, hint);
    const previews = { ...((snapshot && snapshot.link_previews) || {}) };
    for (const [id, preview] of Object.entries(incoming.link_previews || {})) {
      const previous = previews[id];
      previews[id] = { ...previous, ...preview };
      if (previous && previous.thumbnail && !(preview && preview.thumbnail)) previews[id].thumbnail = previous.thumbnail;
    }
    // Reject positions from reads that overlapped a save or predate a newer accepted read.
    let position = snapshot?.position ?? null;
    const stamp = positionReads.get(incoming);
    if (stamp && !stamp.startedDuringSave && !pendingPositionSaves &&
        stamp.save === positionSaveSequence && stamp.read > acceptedPositionRead) {
      acceptedPositionRead = stamp.read;
      position = incoming.position;
      lastSavedPosition = position ? `${position[0]}:${position[1]}` : null;
    }
    return { ...(snapshot || {}), ...incoming, ...snapshotOverrides, position, link_previews: previews, media_hints: Object.fromEntries(mediaHintsByThread) };
  }

  function isSubredditListingThread(thread) {
    return Boolean(thread && !['linked', 'linked_bookmark'].includes(thread.source));
  }

  function commentTime(comment) {
    if (!comment.created) return null;
    const value = /^\d{10}(?:\d{3})?$/.test(comment.created)
      ? Number(comment.created) * (comment.created.length === 10 ? 1000 : 1)
      : Date.parse(comment.created);
    return Number.isFinite(value) ? value : null;
  }

  // Reorder only siblings. Keep the cached order intact so it can be restored,
  // and move existing nodes so collapsed branches and reply controls survive.
  function orderComments(section, thread) {
    const select = section.querySelector('.comment-sort');
    if (!select) return;
    const comments = thread.comments || [];
    const scores = comments.some(c => Number.isInteger(c.score));
    const dates = comments.some(c => commentTime(c) != null);
    for (const option of select.options) {
      option.disabled = option.value === 'top' ? !scores : ['new', 'old'].includes(option.value) && !dates;
    }
    const selected = [...select.options].find(o => !o.disabled && o.value === preferences.commentSort);
    const mode = select.value = selected?.value || (scores ? 'top' : dates ? 'new' : 'replies');
    const summary = section.querySelector('.sort-explanation');
    const description = { top: 'Highest score first', new: 'Newest first', old: 'Oldest first', replies: 'Most direct replies first' }[mode];
    const missing = [!scores && 'scores', !dates && 'dates'].filter(Boolean).join(' and ');
    if (summary) summary.textContent = description + ' among downloaded comments. Replies stay with their parent.' +
      (missing && comments.length ? ' Refresh to check for missing ' + missing + '.' : '');
    select.title = !scores || !dates
      ? 'Refresh the thread to check for missing scores or dates.' : 'Comments with missing values sort last.';
    section.dataset.sorted = mode;
    const groups = makeCommentTree(thread);
    const nodes = new Map([...section.querySelectorAll('.comment')].map(n => [n.dataset.commentId, n]));
    const key = c => {
      if (mode === 'replies') return -(groups.get(c.id)?.length || 0);
      if (mode === 'top') return Number.isInteger(c.score) ? -c.score : Infinity;
      const stamp = commentTime(c);
      return stamp == null ? Infinity : mode === 'new' ? -stamp : stamp;
    };
    for (const siblings of groups.values()) {
      if (siblings.length < 2) continue;
      siblings.sort((a, b) => key(a) - key(b));
      const list = nodes.get(siblings[0].id)?.parentElement;
      if (!list) continue;
      let next = list.firstElementChild;
      for (const item of siblings) {
        const node = nodes.get(item.id);
        if (node?.parentElement !== list) continue;
        if (node !== next) moveComment(list, node, next);
        else next = next.nextElementSibling;
      }
    }
  }

  // A move within the same document can preserve active media and focus on
  // engines that support moveBefore. Older WebKit still keeps the same nodes.
  function moveComment(list, node, next) {
    if (list.moveBefore && list.isConnected && node.isConnected) list.moveBefore(node, next);
    else list.insertBefore(node, next);
  }

  const checkedBranches = new WeakMap();
  const checkedRankings = new WeakMap();
  const commentDownloads = new Map();
  const rankings = { top: 'top comments', new: 'newest comments', old: 'oldest comments', controversial: 'controversial comments', best: 'best comments' };

  function markBranchChecked(section, id) {
    if (!checkedBranches.has(section)) checkedBranches.set(section, new Set());
    checkedBranches.get(section).add(id);
  }

  function remainingBranches(section) {
    const checked = checkedBranches.get(section);
    return [...section.querySelectorAll('.comment-actions > button[data-testid^="focused-replies-"]')]
      .map(button => button.closest('.comment').dataset.commentId).filter(id => !checked?.has(id));
  }

  function updateBranchAction(section) {
    const next = section?.querySelector('.next-branch');
    if (!next) return;
    const id = section.dataset.threadId;
    const batch = commentDownloads.get(id);
    const busy = focusedRepliesInFlight.has(id) || discussionRefreshInFlight.has(id);
    const refresh = section.querySelector('.discussion-refresh');
    if (refresh) refresh.setAttribute('aria-disabled', String(busy || Boolean(batch)));
    const rankingsLeft = (checkedRankings.get(section)?.size || 0) < Object.keys(rankings).length;
    const available = section.dataset.complete !== 'yes' &&
      ((section.dataset.more === 'yes' && rankingsLeft) || remainingBranches(section).length);
    next.hidden = !batch && !available;
    next.textContent = batch ? (batch.stop ? 'Stopping…' : 'Stop') : 'Download more';
    next.title = batch ? 'Keep what is saved and stop after this request' : 'Get more comments from Reddit and check up to six reply threads';
    next.setAttribute('aria-disabled', String(batch ? batch.stop : busy));
  }

  // Insert new rows and repair nesting without replacing an open discussion,
  // losing folded branches, or restarting the post's player.
  function extendDiscussion(section, thread) {
    const nodes = new Map([...section.querySelectorAll('.comment')].map(n => [n.dataset.commentId, n]));
    const groups = makeCommentTree(thread);
    const root = section.querySelector('.comment-list');
    const empty = new Map();
    const seen = new Set();
    function visit(id, list, depth) {
      for (const comment of groups.get(id) || []) {
        if (seen.has(comment.id)) continue;
        seen.add(comment.id);
        let node = nodes.get(comment.id);
        if (!node) node = renderComment(thread, comment, empty, depth);
        if (node.parentElement !== list) moveComment(list, node, null);
        const card = node.firstElementChild;
        const score = card.querySelector('.comment-head > span:last-child');
        if (score && Number.isInteger(comment.score)) score.textContent = comment.score + ' points';
        const children = node.lastElementChild;
        visit(comment.id, children, depth + 1);
        const count = groups.get(comment.id)?.length || 0;
        const collapse = card.querySelector('[data-testid^="collapse-"]');
        if (collapse && Number(collapse.dataset.childCount) !== count) {
          collapse.disabled = !count;
          collapse.dataset.childCount = String(count);
          collapse.textContent = count ? (children.hidden ? '+ show ' : '− hide ') + count + (count === 1 ? ' reply' : ' replies') : 'no replies';
        }
      }
    }
    visit(thread.id, root, 0);
    reconcileFocusedReplyButtons(thread.id, focusedCommentIdsByThread.get(thread.id) || []);
    updateDiscussionSummary(section, thread);
    updateThreadRowCommentCount(thread.id, thread);
    orderComments(section, thread);
  }

  const recentChecks = new Map();
  const checkedRecently = (id, deep = false) => Date.now() - (recentChecks.get((deep ? 'deep:' : 'standard:') + id) || 0) < 6 * 3600000;
  const frozenPost = id => libraryState.items.some(item => item.kind === 'post' && item.id === id && item.keep_forever);
  let packingId = null;
  function scheduleRankings(section) {
    const id = section.dataset.threadId;
    if (!invoke || section.dataset.more !== 'yes' || !section.querySelector('.discussion-refresh')) return;
    window.setTimeout(() => {
      if (!section.isConnected || ui.view.hidden || ui.readerPanel.hidden || activeId !== id ||
          document.hidden || !navigator.onLine || !$('#auto-replies').checked ||
          hasCachedPostTab(id) || frozenPost(id) || checkedRecently(id) || packingId === id ||
          commentDownloads.has(id) || section.dataset.more !== 'yes') return;
      void downloadMoreComments(section, true);
    }, 650);
  }

  async function downloadMoreComments(section, automatic = false) {
    const id = section.dataset.threadId;
    const pending = commentDownloads.get(id);
    if (pending) {
      pending.stop = true;
      updateBranchAction(section);
      return;
    }
    if (discussionRefreshInFlight.has(id) || focusedRepliesInFlight.has(id) || activeId !== id) return;
    const batch = { stop: false, automatic };
    const visit = searchVisitGeneration;
    const operation = operationSequence;
    const current = () => section.isConnected && activeId === id && !ui.readerPanel.hidden &&
      (!automatic || (!hasCachedPostTab(id) && !frozenPost(id) && packingId !== id)) &&
      visit === searchVisitGeneration && operation === operationSequence;
    const status = section.querySelector('.discussion-refresh-status');
    const report = (message, error = false) => {
      status.hidden = false;
      status.classList.toggle('error', error);
      status.textContent = message;
    };
    const count = () => threadCache.get(id)?.comments?.length || 0;
    const initial = count();
    const preferred = section.querySelector('.comment-sort').value;
    const order = automatic ? rankingOrder : [...new Set([preferred, ...Object.keys(rankings)])].filter(sort => Object.hasOwn(rankings, sort));
    if (!checkedRankings.has(section)) checkedRankings.set(section, new Set());
    const checked = checkedRankings.get(section);
    commentDownloads.set(id, batch);
    updateBranchAction(section);
    let failures = 0;
    let replies = 0;
    try {
      for (const sort of order) {
        if (!current() || batch.stop || section.dataset.more !== 'yes' ||
            (automatic && (!$('#auto-replies').checked || document.hidden || !navigator.onLine))) break;
        if (checked.has(sort)) continue;
        report('Fetching ' + rankings[sort] + ' from Reddit… ' + (count() - initial) + ' added.');
        const owners = ownerGeneration(id);
        const result = await invoke('fetch_comment_listing', { id, sort });
        if (!current() || owners !== ownerGeneration(id)) return;
        const received = validateThreadDownload(result, id);
        const ids = new Set(received.comments.map(c => c.id));
        if (ids.size !== received.comments.length || threadCache.get(id)?.comments.some(c => !ids.has(c.id))) {
          throw new Error('The updated discussion was incomplete.');
        }
        const thread = acceptThreadDownload(result, id, owners, { refreshing: true, fetchPreviews: false });
        checked.add(sort);
        const restore = readingAnchor(section, '.comment-card');
        extendDiscussion(section, thread);
        restore();
      }
      if (current() && checked.size === rankingOrder.length) recentChecks.set('standard:' + id, Date.now());
      // Check active discussions before spending requests on leaf comments.
      const groups = makeCommentTree(threadCache.get(id) || {});
      const branches = automatic ? [] : remainingBranches(section)
        .sort((a, b) => (groups.get(b)?.length || 0) - (groups.get(a)?.length || 0)).slice(0, 6);
      let consecutiveFailures = 0;
      for (const [i, owner] of branches.entries()) {
        if (!current() || batch.stop || section.dataset.complete === 'yes') break;
        report('Checking replies ' + (i + 1) + ' of ' + branches.length + '… ' + (count() - initial) + ' added.');
        const added = await fetchFocusedReplies(id, owner, true);
        if (added == null) {
          failures++;
          if (++consecutiveFailures >= 2) break;
        } else {
          consecutiveFailures = 0;
          replies += added;
        }
      }
      if (!current()) return;
      const added = count() - initial;
      const result = added === 0 ? 'No new comments returned.' : replies === added
        ? 'Loaded ' + added + (added === 1 ? ' reply.' : ' replies.')
        : 'Downloaded ' + added + (added === 1 ? ' new comment.' : ' new comments.');
      report((batch.stop ? 'Stopped. ' : '') + result + (failures ? ' Some replies could not be checked.' : ''), Boolean(failures));
    } catch (error) {
      if (current()) report('Kept ' + count() + ' comments. Download interrupted. ' + explainError(error), true);
    } finally {
      commentDownloads.delete(id);
      const mounted = ui.view.querySelector('#discussion-comments');
      if (mounted?.dataset.threadId === id) {
        const button = mounted.querySelector('.next-branch');
        const focused = document.activeElement === button;
        updateBranchAction(mounted);
        if (focused && button.hidden) mounted.querySelector('.discussion-refresh')?.focus({preventScroll:true});
      }
    }
  }

  function discussionTools(section, thread) {
    const controls = element('div', 'comment-tools');
    const label = element('label', 'comment-sort-label', 'Sort by');
    const select = element('select', 'select-control comment-sort');
    select.setAttribute('aria-label', 'Sort downloaded comments');
    for (const [value, name] of [['top', 'Top'], ['new', 'Newest'], ['old', 'Oldest'], ['replies', 'Most replies']]) {
      select.add(new Option(name, value));
    }
    select.addEventListener('change', () => {
      preferences.commentSort = select.value;
      savePreferences();
      orderComments(section, threadCache.get(thread.id) || thread);
      updateBranchAction(section);
    });
    label.append(select);
    controls.append(label);
    if (invoke && section.querySelector('.discussion-refresh')) {
      const next = element('button', 'button primary next-branch', 'Download more');
      next.type = 'button';
      next.hidden = true;
      next.addEventListener('click', () => void downloadMoreComments(section));
      section.querySelector('.comments-heading').append(next);
    }
    controls.append(element('span', 'small muted sort-explanation'));
    section.append(controls);
  }

  function updateDiscussionSummary(section, thread) {
    const downloaded = thread.comments?.length || 0;
    const total = thread.comment_count;
    // The local thread can retain replies omitted from a newer listing.
    // Never use a smaller source estimate as the progress denominator.
    const hasTotal = Number.isSafeInteger(total) && total >= downloaded;
    const header = section.querySelector('.comments-header');
    section.dataset.more = (hasTotal ? total > downloaded : !Number.isSafeInteger(total)) ? 'yes' : 'no';
    section.dataset.complete = hasTotal && total === downloaded ? 'yes' : 'no';
    header.textContent = thread.comments_status === 'not_loaded' ? 'Not downloaded'
      : hasTotal && total > downloaded ? `${downloaded} of ${total} downloaded` : `${downloaded} downloaded`;
    header.title = 'Comments available offline. Reddit may count hidden or removed replies.';
  }

  function offerNewComments(section, thread) {
    const pending = unreadReplies.get(thread.id);
    if (!pending?.size) return;
    const list = section.querySelector('.comment-list');
    const fresh = [...list.querySelectorAll('.comment')].filter(row => pending.has(row.dataset.commentId));
    if (!fresh.length) return;
    for (const row of fresh) {
      row.classList.add('new-comment');
      row.querySelector('.comment-identity').append(element('strong', 'new-label', 'New'));
    }
    const label = 'Show ' + fresh.length + ' new';
    const filter = element('button', 'button secondary show-new', label);
    filter.title = 'Newly downloaded comments with their parents';
    filter.setAttribute('aria-pressed', 'false');
    filter.onclick = () => {
      const active = list.classList.toggle('only-new');
      filter.setAttribute('aria-pressed', String(active));
      filter.textContent = active ? 'All comments' : label;
    };
    const clear = element('button', 'button secondary', 'Mark read');
    clear.onclick = () => {
      unreadReplies.delete(thread.id);
      list.classList.remove('only-new');
      fresh.forEach(row => row.classList.remove('new-comment'));
      list.querySelectorAll('.new-label').forEach(node => node.remove());
      filter.remove();
      clear.remove();
      section.querySelector('.discussion-refresh')?.focus({ preventScroll: true });
    };
    section.querySelector('.comments-heading').append(filter, clear);
  }

  function renderDiscussion(thread) {
    const section = element('section', 'discussion-comments');
    section.id = 'discussion-comments';
    section.dataset.threadId = thread.id;
    const comments = Array.isArray(thread.comments) ? thread.comments : [];
    const isPartial = thread.comments_status === 'partial_browser' || thread.comments_status === 'partial_proxy';
    const totalComments = thread.comment_count;
    const hasTotalComments = Number.isSafeInteger(totalComments) && totalComments >= 0;
    const header = element('div', 'comments-header');
    const refreshState = discussionRefreshStates.get(thread.id) || {};
    const heading = element('div', 'comments-heading');
    heading.append(element('h2', 'discussion-title', 'Comments'), header);
    if (['browser', 'proxy'].includes(thread.source)) {
      const refresh = element('button', 'button secondary discussion-refresh', refreshState.error ? 'Retry refresh' : (refreshState.loading ? 'Refreshing…' : comments.length ? 'Refresh' : 'Download comments'));
      refresh.title = 'Check the main thread for updates';
      refresh.type = 'button';
      refresh.setAttribute('aria-disabled', String(Boolean(refreshState.loading)));
      refresh.setAttribute('aria-label', refreshState.error ? 'Retry refreshing this discussion' : 'Refresh discussion comments from Reddit');
      refresh.addEventListener('click', () => void refreshDiscussion(thread.id));
      heading.append(refresh);
    }
    section.append(heading);
    if (comments.length) discussionTools(section, thread);
    const status = element('p', `small muted discussion-refresh-status${refreshState.error ? ' error' : ''}`, refreshState.message || '');
    status.hidden = !refreshState.message;
    status.setAttribute('role', 'status');
    status.setAttribute('aria-live', 'polite');
    section.append(status);
    updateDiscussionSummary(section, thread);
    if (thread.comments_status === 'not_loaded') {
      const note = hasTotalComments && totalComments > 0
        ? `No comments are downloaded yet. Reddit reports ${totalComments}.`
        : 'Comments have not been downloaded yet.';
      section.append(element('p', 'muted comment-note cached-listing-note', postLoadsInFlight.has(thread.id) ? 'Loading comments…' : note));
    } else if (comments.length) {
      const list = element('div', 'comment-list');
      const byParent = makeCommentTree(thread);
      for (const root of (byParent.get(thread.id) || [])) list.append(renderComment(thread, root, byParent, 0));
      section.append(list);
      orderComments(section, thread);
      offerNewComments(section, thread);
      updateBranchAction(section);
      scheduleRankings(section);
    } else {
      const note = hasTotalComments && totalComments > 0
        ? `No replies are available in the downloaded text. Reddit reports ${totalComments} comments.`
        : hasTotalComments && totalComments === 0 && !isPartial
          ? 'No comments yet.'
          : 'No comments are available in the downloaded text.';
      section.append(element('p', 'muted comment-note', note));
    }
    return section;
  }

  function updateThreadRowCommentCount(id, thread) {
    const row = ui.list.querySelector(`[data-thread-id="${CSS.escape(id)}"]`);
    const meta = row?.querySelector('.thread-meta');
    if (!meta) return;
    let count = meta.querySelector('.thread-comment-count');
    const total = thread.comment_count !== null && thread.comment_count !== undefined ? Number(thread.comment_count) : NaN;
    if (Number.isSafeInteger(total) && total >= 0) {
      if (!count) { count = element('span', 'thread-comment-count'); meta.append(count); }
      count.className = 'thread-comment-count';
      count.textContent = `${total} ${total === 1 ? 'comment' : 'comments'}`;
      count.title = 'Total comments reported by Reddit';
    } else if (loadedThreadIds.has(id) && Array.isArray(thread.comments)) {
      if (!count) { count = element('span', 'thread-comment-count cached'); meta.append(count); }
      count.className = 'thread-comment-count cached';
      count.textContent = `${thread.comments.length} cached`;
      count.title = `${thread.comments.length} comments stored locally; total Reddit comment count is unavailable.`;
    } else count?.remove();
  }

  // Keep the first visible card at its pixel offset when the ranking changes.
  function readingAnchor(root, selector) {
    const y = window.scrollY;
    if (y < 1) return () => window.scrollTo(0, y);
    const visible = [...root.querySelectorAll(selector)].find(row => {
      const rect = row.getBoundingClientRect();
      return rect.bottom > 80 && rect.top < innerHeight;
    });
    const key = visible?.closest('[data-comment-id], [data-thread-id]')?.dataset;
    const top = visible?.getBoundingClientRect().top;
    return () => {
      const item = key?.commentId ? root.querySelector('[data-comment-id="' + CSS.escape(key.commentId) + '"] > .comment-card')
        : key?.threadId ? root.querySelector('[data-thread-id="' + CSS.escape(key.threadId) + '"]') : null;
      if (item?.getClientRects().length) window.scrollBy(0, item.getBoundingClientRect().top - top);
      else window.scrollTo(0, y);
    };
  }

  async function refreshDiscussion(id) {
    if (discussionRefreshInFlight.has(id) || focusedRepliesInFlight.has(id) || commentDownloads.has(id)) return;
    lastChecked.set('comment:' + id, Date.now());
    const baseline = threadCache.get(id);
    const known = new Set(baseline?.comments?.map(row => row.id));
    const flight = {};
    discussionRefreshInFlight.set(id, flight);
    discussionRefreshStates.set(id, { loading: true, message: 'Refreshing discussion from Reddit.', error: '' });
    const section = ui.view.querySelector('#discussion-comments');
    const refreshButton = section?.querySelector('.discussion-refresh');
    updateBranchAction(section);
    const status = section?.querySelector('.discussion-refresh-status');
    if (refreshButton) { refreshButton.setAttribute('aria-disabled', 'true'); refreshButton.textContent = 'Refreshing…'; }
    if (status) { status.hidden = false; status.classList.remove('error'); status.textContent = 'Refreshing discussion from Reddit.'; }
    try {
      const requestOwners = ownerGeneration(id);
      const result = await invoke('fetch_thread', { id, include_media: false, refresh: true });
      const previousCandidateSource = videoCandidateSourceKey(id);
      const thread = acceptThreadDownload(result, id, requestOwners, { refreshing: true });
      const added = baseline?.comments_status === 'not_loaded' ? [] : thread.comments.filter(row => !known.has(row.id));
      if (added.length) {
        const pending = unreadReplies.get(id) || new Set();
        added.forEach(row => pending.add(row.id));
        unreadReplies.set(id, pending);
      }
      const mediaSourceChanged = previousCandidateSource !== videoCandidateSourceKey(id);
      if (mediaHintsByThread.get(id)?.kind === 'video' || mediaSourceChanged) {
        videoStreamCandidates.delete(id);
        void prepareVideoStreamCandidate(id, true);
      }
      // Old assets must not suppress a newly eligible article. Leave mounted media alone.
      if (result.media.length || mediaSourceChanged || !mediaByThread.has(id)) mediaByThread.set(id, result.media);
      discussionRefreshStates.set(id, { loading: false, message: `Discussion updated · ${thread.comments.length} comments downloaded.`, error: '' });
      updateThreadRowCommentCount(id, thread);
      if (activeId !== id || ui.readerPanel.hidden || ui.view.hidden) return;
      const currentSection = ui.view.querySelector('#discussion-comments');
      if (!currentSection) return;
      const focusedComment = document.activeElement.closest?.('.comment')?.dataset.commentId || null;
      const focusRefresh = document.activeElement.classList?.contains('discussion-refresh');
      const restore = readingAnchor(ui.view, '.comment-card');
      const replacement = replaceDiscussion(thread, currentSection, true);
      if (currentSection.querySelector('.only-new')) replacement.querySelector('.show-new')?.click();
      releaseMediaWatchesWithin(currentSection);
      currentSection.replaceWith(replacement);
      reconcileArticleSlot(thread);
      // Adopt new media hints/assets without interrupting an already mounted player.
      const mediaContent = ui.view.querySelector('.reader-media-slot')?.firstElementChild;
      if (!mediaContent || mediaContent.classList.contains('reader-media-pending')) refreshReaderMedia(id);
      if (focusedComment) {
        const target = [...ui.view.querySelectorAll('.comment')].find((item) => item.dataset.commentId === focusedComment);
        restoreReaderFocus(target?.getClientRects().length ? target : ui.view);
      } else if (focusRefresh) ui.view.querySelector('.discussion-refresh')?.focus({ preventScroll: true });
      restore();
      if (added.length) toast(added.length + ' new ' + (added.length === 1 ? 'comment' : 'comments') + ' · See Comments');
    } catch (error) {
      const message = `Could not refresh comments. Your downloaded discussion is still available. ${explainError(error)}`;
      discussionRefreshStates.set(id, { loading: false, message, error: explainError(error) });
      if (activeId === id && !ui.readerPanel.hidden) {
        const currentSection = ui.view.querySelector('#discussion-comments');
        const currentStatus = currentSection?.querySelector('.discussion-refresh-status');
        const currentButton = currentSection?.querySelector('.discussion-refresh');
        if (currentStatus) { currentStatus.hidden = false; currentStatus.classList.add('error'); currentStatus.textContent = message; }
        if (currentButton) { currentButton.setAttribute('aria-disabled', 'false'); currentButton.textContent = 'Retry refresh'; }
      }
    } finally {
      if (discussionRefreshInFlight.get(id) === flight) {
        discussionRefreshInFlight.delete(id);
        if (activeId === id) updateBranchAction(ui.view.querySelector('#discussion-comments'));
      }
    }
  }

  function updateFeedSelection() {
    const selected = activeId && ui.list.querySelector('.thread-item[data-thread-id="' + CSS.escape(activeId) + '"]');
    for (const card of ui.list.querySelectorAll('.thread-item[aria-current="true"], .thread-item[aria-busy="true"]')) {
      if (card === selected) continue;
      card.setAttribute('aria-current', 'false');
      card.setAttribute('aria-busy', 'false');
    }
    if (selected) {
      selected.setAttribute('aria-current', 'true');
      selected.setAttribute('aria-busy', String(activeId === pendingId));
      const thread = currentThread();
      if (thread) updateThreadRowCommentCount(activeId, thread);
    }
  }

  function draw({ sharedAnchor = false, readerOnly = false } = {}) {
    if (!snapshot || !Array.isArray(snapshot.threads)) {
      setReaderMessage('The native cache returned an invalid snapshot.', true);
      return;
    }
    if (readerOnly && ui.browsePanel.hidden) updateFeedSelection();
    else {
      renderList();
      renderSubreddits();
    }
    renderPostTabs();
    if (!readerOnly || $('#diagnostics-dialog').open) refreshDiagnostics(snapshot);
    if (activeId && unavailableThreadIds.has(activeId)) {
      setReaderMessage('This post is no longer cached. Fetch its subreddit again to read it.');
      return;
    }
    const selected = currentThread();
    if (selected && loadedThreadIds.has(activeId)) {
      const anchor = pendingAnchor;
      pendingAnchor = null;
      openThread(selected, anchor, sharedAnchor);
      return;
    }
    const threads = redditSearch ? redditSearch.threads : (listingBySubreddit.get(activeSubreddit) || []);
    if (!threads.length) {
      if (!activeId) setReaderMessage('No source listing is loaded. Fetch a subreddit above.');
      return;
    }
    if (!activeId || !selected) {
      setReaderMessage('Choose a post to fetch its comments and media.');
      return;
    }
    setReaderMessage('Fetching this post’s comments and media…');
  }

  function rememberSnapshotThreads(result) {
    window.communityDirectory.observe(result.threads);
    for (const thread of result.threads) {
      threadCache.set(thread.id, mergeThreadListingData(threadCache.get(thread.id), thread));
    }
    for (const [subreddit, listing] of listingBySubreddit) {
      listingBySubreddit.set(subreddit, listing.map((thread) => threadCache.get(thread.id) || thread));
    }
  }

  function mergeThreadListingData(cached, incoming) {
    if (!cached) return incoming;
    const hasFullCachedThread = loadedThreadIds.has(incoming.id);
    const hasSourceCount = incoming.comment_count !== null && incoming.comment_count !== undefined
      && Number.isSafeInteger(Number(incoming.comment_count)) && Number(incoming.comment_count) >= 0;
    return {
      ...cached,
      ...incoming,
      title: incoming.title || cached.title,
      body: hasFullCachedThread ? cached.body : (incoming.body || cached.body),
      comments: hasFullCachedThread ? cached.comments : (Array.isArray(incoming.comments) && incoming.comments.length ? incoming.comments : (cached.comments || incoming.comments || [])),
      comments_status: hasFullCachedThread ? cached.comments_status : (Array.isArray(incoming.comments) && incoming.comments.length) || !cached.comments_status
        ? incoming.comments_status
        : cached.comments_status,
      missing: hasFullCachedThread ? cached.missing : (Array.isArray(incoming.missing) && incoming.missing.length ? incoming.missing : (cached.missing || incoming.missing || [])),
      media_urls: hasFullCachedThread ? cached.media_urls : (Array.isArray(incoming.media_urls) && incoming.media_urls.length ? incoming.media_urls : (cached.media_urls || incoming.media_urls || [])),
      comment_count: hasSourceCount ? Number(incoming.comment_count) : cached.comment_count,
    };
  }

  function persistListings() {
    preferences.listings = Object.fromEntries([...listingBySubreddit.entries()].map(([subreddit, threads]) => [subreddit, threads.map((thread) => thread.id)]));
    preferences.listingSpecs = Object.fromEntries(listingSpecBySubreddit);
    savePreferences();
  }

  function installSourceListing(subreddit, threads, spec) {
    autoAttempts.clear();
    ui.fetchAllMediaStatus.textContent = '';
    const sourceListing = threads.filter(isSubredditListingThread).map((thread) => {
      unavailableThreadIds.delete(thread.id);
      if (!threadCache.has(thread.id)) threadCache.set(thread.id, thread);
      return thread;
    });
    listingBySubreddit.set(subreddit, sourceListing);
    listingSpecBySubreddit.set(subreddit, spec);
    persistListings();
  }

  function mergeImportedListings(threads) {
    const groups = new Map();
    for (const thread of threads.filter(isSubredditListingThread)) {
      const group = groups.get(thread.subreddit) || [];
      group.push(thread);
      groups.set(thread.subreddit, group);
    }
    for (const [subreddit, incoming] of groups) {
      const listing = listingBySubreddit.get(subreddit) || [];
      const known = new Set(listing.map((thread) => thread.id));
      listingBySubreddit.set(subreddit, listing.concat(incoming.filter((thread) => !known.has(thread.id))));
    }
    if (!listingBySubreddit.has(activeSubreddit) && groups.size) {
      activeSubreddit = groups.keys().next().value;
      preferences.lastSubreddit = activeSubreddit;
      ui.input.value = `/r/${activeSubreddit}`;
    }
    persistListings();
  }

  function hydrateListings(result) {
    rememberSnapshotThreads(result);
    let droppedLinkedIds = false;
    for (const [subreddit, storedIds] of Object.entries(preferences.listings)) {
      const ids = storedIds.filter((id) => {
        const thread = threadCache.get(id);
        return !thread || isSubredditListingThread(thread);
      });
      if (ids.length !== storedIds.length) {
        preferences.listings[subreddit] = ids;
        droppedLinkedIds = true;
      }
      const listing = ids.map((id) => threadCache.get(id)).filter(isSubredditListingThread);
      if (listing.length === ids.length && listing.length) {
        listingBySubreddit.set(subreddit, listing);
        const spec = preferences.listingSpecs?.[subreddit];
        if (['hot', 'new', 'top', 'rising'].includes(spec?.sort)
          && ['hour', 'day', 'week', 'month', 'year', 'all'].includes(spec.period)) {
          const { sort, period } = spec;
          listingSpecBySubreddit.set(subreddit, { sort, period, publicHome: subreddit === 'popular' && sort === 'hot' && spec.publicHome === true });
        }
      }
    }
    if (!listingBySubreddit.has(activeSubreddit)) {
      const browseableThreads = result.threads.filter(isSubredditListingThread);
      const fallback = browseableThreads.filter((thread) => thread.subreddit === activeSubreddit);
      if (fallback.length && !preferences.listings[activeSubreddit]) listingBySubreddit.set(activeSubreddit, fallback);
      else if (browseableThreads.length) {
        const fallbackName = browseableThreads[0].subreddit;
        const fallbackIds = preferences.listings[fallbackName];
        const fallbackThreads = fallbackIds ? fallbackIds.map((id) => threadCache.get(id)).filter(isSubredditListingThread) : browseableThreads.filter((thread) => thread.subreddit === fallbackName);
        if (fallbackThreads.length && (!fallbackIds || fallbackThreads.length === fallbackIds.length)) {
          activeSubreddit = fallbackName;
          listingBySubreddit.set(activeSubreddit, fallbackThreads);
          preferences.lastSubreddit = activeSubreddit;
          ui.input.value = `/r/${activeSubreddit}`;
        }
      }
    }
    // A legacy cached listing has no recorded request. Preserve its initial
    // fallback label until a source fetch replaces those rows.
    for (const subreddit of listingBySubreddit.keys()) {
      if (!listingSpecBySubreddit.has(subreddit)) {
        listingSpecBySubreddit.set(subreddit, { sort: preferences.postSort, period: preferences.topPeriod, publicHome: false });
      }
    }
    if (droppedLinkedIds) savePreferences();
  }

  async function receiveSnapshot(result, selectedId = null, selectedAnchor = null) {
    if (!result || !Array.isArray(result.threads) || !result.diagnostics) {
      throw new Error('Native command returned an invalid Snapshot.');
    }
    snapshot = mergeSnapshot(result);
    for (const thread of result.threads) unavailableThreadIds.delete(thread.id);
    rememberSnapshotThreads(result);
    if (listingBySubreddit.size === 0) {
      hydrateListings(result);
    }
    activeId = selectedId && loadedThreadIds.has(selectedId) ? selectedId : null;
    if (articleVisit?.id !== activeId) articleVisit = null;
    pendingAnchor = selectedAnchor || null;
    renderPostTabs();
    draw();
    requestLinkPreviews(snapshot.threads);
  }

  function validateThreadDownload(result, id, { allowNotLoaded = false } = {}) {
    if (!result || !result.snapshot || !Array.isArray(result.media)) {
      throw new Error('Native command returned an invalid ThreadDownload.');
    }
    if (!Array.isArray(result.snapshot.threads) || !result.snapshot.threads.some((thread) => thread.id === id)) {
      throw new Error('ThreadDownload did not include the requested post.');
    }
    const thread = result.snapshot.threads.find((item) => item.id === id);
    if (thread.comments_status === 'not_loaded' && !allowNotLoaded) throw new Error('The post comments were not fetched.');
    if (!result.snapshot.diagnostics) throw new Error('ThreadDownload snapshot diagnostics are missing.');
    return thread;
  }

  function getThreadDownload(id) {
    let pending = threadDownloadsInFlight.get(id);
    if (!pending) {
      const memoryReady = loadedThreadIds.has(id) && mediaByThread.has(id) && threadCache.has(id) && threadCache.get(id).comments_status !== 'not_loaded';
      const fetch = () => {
        const requestSource = mediaSourceKey(threadCache.get(id));
        const requestOwners = ownerGeneration(id);
        return invoke('fetch_thread', { id }).then((result) => {
          const current = threadCache.get(id);
          const currentSource = mediaSourceKey(current);
          const returned = validateThreadDownload(result, id);
          if (currentSource !== requestSource && mediaSourceKey(returned) !== currentSource) {
            throw new Error('The post media changed while loading. Try loading it again.');
          }
          const preserveDiscussion = Boolean(current && loadedThreadIds.has(id) && current.comments_status !== 'not_loaded');
          // Native snapshots owners before the media wait; don't roll back a newer discussion transaction.
          const thread = acceptThreadDownload(result, id, requestOwners, { preserveDiscussion });
          if (mediaSourceKey(thread) !== currentSource) videoStreamCandidates.delete(id);
          const media = result.media;
          mediaByThread.set(id, media);
          const cached = result.cache?.comments_hit === true && result.cache?.media_hit === true;
          return { cached, thread, media };
        });
      };
      pending = (memoryReady
        ? invoke('validate_cached_media', { id }).then((valid) => {
          if (typeof valid !== 'boolean') throw new Error('Native cache validation returned an invalid result.');
          if (valid && loadedThreadIds.has(id) && mediaByThread.has(id) && threadCache.has(id)) {
            return { cached: true, thread: threadCache.get(id), media: mediaByThread.get(id) };
          }
          invalidateThreadMedia(id);
          return fetch();
        })
        : fetch()
      ).finally(() => threadDownloadsInFlight.delete(id));
      threadDownloadsInFlight.set(id, pending);
    }
    return pending;
  }

  function listedMediaCandidates() {
    const threads = redditSearch ? (redditSearch.threads || []) : (listingBySubreddit.get(activeSubreddit) || []);
    return threads.filter((thread) => {
      const hint = mediaHintsByThread.get(thread.id);
      const assets = mediaByThread.get(thread.id);
      return Boolean((hint && Number(hint.count) > 0) || (assets && assets.length));
    });
  }

  function autoMediaEnabled() {
    return preferences.autoMediaAll === true ||
      (!redditSearch && Array.isArray(preferences.autoMediaFeeds) && preferences.autoMediaFeeds.includes(activeSubreddit));
  }

  function changeAutomaticMedia() {
    const feeds = new Set(Array.isArray(preferences.autoMediaFeeds) ? preferences.autoMediaFeeds : []);
    const all = autoMediaScope.value === 'all';
    preferences.autoMediaAll = all && autoMedia.checked;
    if (all && !autoMedia.checked && !redditSearch) feeds.delete(activeSubreddit);
    if (!all) {
      if (autoMedia.checked) feeds.add(activeSubreddit);
      else feeds.delete(activeSubreddit);
    }
    preferences.autoMediaFeeds = [...feeds];
    savePreferences();
    if (!autoMediaEnabled()) autoAttempts.clear();
    if (bulkMediaRun?.automatic && !autoMediaEnabled()) {
      bulkMediaRun.cancelled = true;
      ui.fetchAllMediaStatus.textContent = 'Stopping after current downloads…';
    }
    updateFetchAllMediaControl();
    scheduleAutomaticMedia();
  }

  function scheduleAutomaticMedia() {
    if (!invoke || !autoMediaEnabled() || redditSearch?.cached || redditSearch?.web || redditSearch?.feed) return;
    autoMediaPending = true;
    queueMicrotask(() => {
      if (!autoMediaPending || bulkMediaRun || ui.list.inert || pendingCommunityTransition) return;
      autoMediaPending = false;
      if (autoMediaEnabled()) void fetchAllListedMedia(true);
    });
  }

  function updateFetchAllMediaControl() {
    const here = autoMediaScope.options[0];
    const scope = redditSearch ? 'search' : activeSubreddit;
    here.textContent = 'r/' + activeSubreddit;
    here.disabled = Boolean(redditSearch);
    if (autoMediaScope.dataset.feed !== scope || preferences.autoMediaAll === true || redditSearch) {
      autoMediaScope.value = redditSearch || preferences.autoMediaAll === true ? 'all' : 'here';
      autoMediaScope.dataset.feed = scope;
    }
    autoMedia.checked = autoMediaEnabled();
    autoMedia.setAttribute('aria-label', 'Automatically fetch all media for ' + autoMediaScope.selectedOptions[0].textContent);
    autoMedia.disabled = autoMediaScope.disabled = !invoke || ui.list.inert;
    const candidates = listedMediaCandidates();
    ui.fetchAllMedia.disabled = ui.list.inert || (!bulkMediaRun && candidates.length === 0);
    ui.fetchAllMedia.textContent = bulkMediaRun ? 'Cancel fetch all' : 'Fetch all media';
    ui.fetchAllMedia.setAttribute('aria-label', bulkMediaRun ? 'Cancel fetching media for listed posts' : `Fetch media for ${candidates.length} listed posts`);
  }

  function validVideoStreamCandidate(candidate) {
    try {
      const url = new URL(candidate);
      return url.protocol === 'https:' && url.hostname === 'v.redd.it' && !url.username && !url.password && !url.port && !url.hash
        && /^\/[A-Za-z0-9_-]+\/HLSPlaylist\.m3u8$/.test(url.pathname);
    } catch (_) { return false; }
  }

  function supportsNativeHls() {
    try { return Boolean(document.createElement('video').canPlayType('application/vnd.apple.mpegurl')); }
    catch (_) { return false; }
  }

  function inlineVideoActionLabel(id) {
    if ((mediaByThread.get(id) || []).some((asset) => asset?.kind === 'video')) return 'Show video';
    return videoStreamCandidates.get(id)?.candidate && supportsNativeHls() ? 'Play video' : 'Load video';
  }

  function videoCandidateSourceKey(id) {
    return mediaSourceKey(threadCache.get(id));
  }

  function mediaSourceKey(thread) {
    return thread ? JSON.stringify([thread.source || '', thread.permalink || '', thread.link_url || '', thread.media_urls || []]) : '';
  }

  function stopStreamPlayer(stream) {
    try { stream.player.pause(); } catch (_) { /* detached player */ }
    stream.player.removeAttribute('src');
    try { stream.player.load(); } catch (_) { /* detached player */ }
  }

  function fallbackFromVideoStream(id, stream, message) {
    if (streamPlayersByThread.get(id) !== stream) return;
    stream.failed = true;
    streamPlayersByThread.delete(id);
    stopStreamPlayer(stream);
    stream.status.textContent = message;
    void loadInlineMedia(id);
  }

  function prepareVideoStreamCandidate(id, force = false) {
    const sourceKey = videoCandidateSourceKey(id);
    const existing = videoStreamCandidates.get(id);
    if (existing?.sourceKey === sourceKey) {
      if (existing.promise) return existing.promise;
      if (existing.candidate && !force) return Promise.resolve(existing.candidate);
      if (!force && existing.retryAt > Date.now()) return Promise.resolve(null);
    }
    const state = { candidate: null, ready: false, promise: null, sourceKey, retryAt: 0 };
    state.promise = Promise.resolve().then(() => invoke('video_stream_candidate', { id })).then((candidate) => {
      state.candidate = typeof candidate === 'string' && validVideoStreamCandidate(candidate) ? candidate : null;
      return state.candidate;
    }).catch(() => null).finally(() => {
      state.ready = true;
      if (!state.candidate) state.retryAt = Date.now() + 4000;
      const button = ui.list.querySelector(`[data-thread-id="${CSS.escape(id)}"] .inline-media-toggle`);
      const thread = threadCache.get(id);
      const hint = mediaHintsByThread.get(id);
      if (button && hint?.kind === 'video' && !inlineExpanded.has(id)) {
        const label = inlineVideoActionLabel(id);
        button.textContent = label;
        button.setAttribute('aria-label', `${label.replace(/ video$/, '')} ${thread?.title || 'Reddit'} video`);
      }
    });
    videoStreamCandidates.set(id, state);
    return state.promise;
  }

  function startInlineVideoStream(id, region) {
    const candidate = videoStreamCandidates.get(id)?.candidate;
    if ((mediaByThread.get(id) || []).some((asset) => asset?.kind === 'video')) return false;
    if (!candidate || !validVideoStreamCandidate(candidate) || !supportsNativeHls()) return false;
    const probe = document.createElement('video');
    probe.controls = true;
    probe.preload = 'metadata';
    probe.playsInline = true;
    probe.setAttribute('aria-label', 'Reddit video stream player');
    const panel = element('div', 'streaming-media-panel');
    const status = element('p', 'small muted streaming-media-status', 'Streaming from Reddit · saving offline…');
    status.setAttribute('role', 'status');
    status.setAttribute('aria-live', 'polite');
    panel.append(probe, status);
    probe.src = candidate;
    region.replaceChildren(panel);
    const stream = { player: probe, panel, status, failed: false, playbackBlocked: false, offlineReady: false };
    streamPlayersByThread.set(id, stream);
    probe.addEventListener('error', () => {
      if (streamPlayersByThread.get(id) !== stream) return;
      fallbackFromVideoStream(id, stream, 'Reddit could not play this stream. Trying the offline video…');
    });
    const play = probe.play();
    if (play && typeof play.catch === 'function') play.catch((error) => {
      if (streamPlayersByThread.get(id) !== stream) return;
      if (error?.name === 'NotAllowedError') {
        stream.playbackBlocked = true;
        status.textContent = `Streaming from Reddit · press Play in the player${stream.offlineReady ? ' · saved for offline.' : ' · saving offline…'}`;
      } else fallbackFromVideoStream(id, stream, 'Reddit could not start this stream. Trying the offline video…');
    });
    void loadInlineMedia(id);
    return true;
  }

  async function loadInlineMedia(id) {
    const inline = ui.list.querySelector(`[data-inline-media-for="${CSS.escape(id)}"]`);
    if (!inline) return false;
    const existingMedia = inline.querySelector('.media-section');
    const streamed = streamPlayersByThread.get(id);
    const progress = element('p', 'muted small inline-media-progress', existingMedia ? 'Checking cached post and media…' : 'Saving video for offline…');
    if (existingMedia || streamed?.player.isConnected) inline.append(progress);
    else inline.replaceChildren(progress);
    const startedAt = performance.now();
    try {
      const download = await getThreadDownload(id);
      const current = ui.list.querySelector(`[data-inline-media-for="${CSS.escape(id)}"]`);
      if (!current || !inlineExpanded.has(id)) return download.media.length > 0;
      if (!download.media.some(asset => localAssetUrl(asset?.url))) throw new Error('No playable local media was returned.');
      const liveStream = streamPlayersByThread.get(id);
      if (liveStream?.player.isConnected && !liveStream.failed) {
        progress.remove();
        liveStream.offlineReady = download.media.some((asset) => asset?.kind === 'video');
        liveStream.status.textContent = `Streaming from Reddit${liveStream.playbackBlocked ? ' · press Play in the player' : ''} · ${liveStream.offlineReady ? 'saved for offline.' : 'no offline video copy is available yet.'}`;
        updateFetchAllMediaControl();
        recordClientEvent('inline_media', performance.now() - startedAt, download.media.length);
        return true;
      }
      if (existingMedia && download.cached && existingMedia.isConnected) {
        progress.remove();
        updateFetchAllMediaControl();
        recordClientEvent('inline_media', performance.now() - startedAt, download.media.length);
        return true;
      }
      current.replaceChildren(renderMedia(id, { collapsible: false, inline: true }));
      updateFetchAllMediaControl();
      recordClientEvent('inline_media', performance.now() - startedAt, download.media.length);
      return true;
    } catch (error) {
      recordClientEvent('inline_media', performance.now() - startedAt, 0);
      const current = ui.list.querySelector(`[data-inline-media-for="${CSS.escape(id)}"]`);
      if (!current) return;
      const liveStream = streamPlayersByThread.get(id);
      if (liveStream?.player.isConnected && !liveStream.failed) {
        progress.remove();
        liveStream.status.textContent = `Streaming from Reddit · offline save failed: ${explainError(error)}`;
        return;
      }
      const message = element('p', 'small error-text', `Could not load local media. ${explainError(error)} `);
      const retry = element('button', 'link-button', 'Retry');
      retry.type = 'button';
      retry.addEventListener('click', () => void loadInlineMedia(id));
      message.append(retry);
      current.replaceChildren(message);
      return false;
    }
  }

  async function fetchAllListedMedia(automatic = false) {
    if (bulkMediaRun) {
      if (automatic) return;
      bulkMediaRun.cancelled = true;
      autoMediaPending = false;
      ui.fetchAllMediaStatus.textContent = 'Cancelling after current downloads…';
      updateFetchAllMediaControl();
      return;
    }
    const candidates = listedMediaCandidates().filter(thread =>
      !automatic || autoAttempts.get(thread.id) !== mediaSourceKey(thread));
    if (!candidates.length) return;
    const run = { automatic, cancelled: false, completed: 0, failed: 0, total: candidates.length, subreddit: activeSubreddit, search: redditSearch };
    const ownsListing = () => run.subreddit === activeSubreddit && run.search === redditSearch;
    bulkMediaRun = run;
    let active = 0;
    const announce = () => {
      if (!ownsListing()) return;
      const phase = run.cancelled ? 'Cancelling' : 'Fetching';
      ui.fetchAllMediaStatus.textContent = `${phase} ${run.completed} of ${run.total} · ${active} active${run.failed ? ` · ${run.failed} failed` : ''}`;
    };
    updateFetchAllMediaControl();
    announce();
    let cursor = 0;
    const worker = async () => {
      while (!run.cancelled && ownsListing()) {
        const index = cursor++;
        if (index >= candidates.length) return;
        const thread = candidates[index];
        const id = thread.id;
        autoAttempts.set(id, mediaSourceKey(thread));
        const card = ui.list.querySelector(`[data-thread-id="${CSS.escape(id)}"]`);
        if (card) {
          inlineExpanded.add(id);
          const region = card.querySelector('.inline-media');
          const button = card.querySelector('.inline-media-toggle');
          if (region) region.hidden = false;
          if (button) { button.textContent = 'Hide media'; button.setAttribute('aria-expanded', 'true'); }
        }
        active++;
        announce();
        let succeeded = false;
        try {
          // A flair filter can hide a post while it is still part of the feed.
          succeeded = card ? await loadInlineMedia(id) : (await getThreadDownload(id)).media.length > 0;
          if (succeeded && !run.cancelled && ownsListing()) autoAttempts.set(id, mediaSourceKey(threadCache.get(id)));
        } catch (_) { /* Count this failure and continue the other posts. */ }
        if (!succeeded && !run.cancelled && run.subreddit === activeSubreddit) run.failed++;
        active--;
        run.completed++;
        announce();
      }
    };
    try {
      await Promise.all([worker(), worker()]);
      if (ownsListing()) ui.fetchAllMediaStatus.textContent = run.cancelled
        ? `Cancelled · ${run.completed} of ${run.total} processed${run.failed ? ` · ${run.failed} failed` : ''}`
        : `Finished · ${run.completed} posts${run.failed ? ` · ${run.failed} failed` : ''}`;
    } finally {
      if (bulkMediaRun === run) bulkMediaRun = null;
      updateFetchAllMediaControl();
      if (autoMediaPending) scheduleAutomaticMedia();
    }
  }

  async function toggleInlineMedia(id, card) {
    const wasExpanded = inlineExpanded.has(id);
    if (wasExpanded) {
      inlineExpanded.delete(id);
      const region = card.querySelector('.inline-media');
      if (region) region.hidden = true;
      const stream = streamPlayersByThread.get(id);
      if (stream) try { stream.player.pause(); } catch (_) { /* detached player */ }
      const button = card.querySelector('.inline-media-toggle');
      if (button) { button.textContent = mediaHintsByThread.get(id)?.kind === 'video' ? inlineVideoActionLabel(id) : 'Expand media'; button.setAttribute('aria-expanded', 'false'); }
      return;
    }
    inlineExpanded.add(id);
    const region = card.querySelector('.inline-media');
    const button = card.querySelector('.inline-media-toggle');
    if (region) region.hidden = false;
    if (button) { button.textContent = mediaHintsByThread.get(id)?.kind === 'video' ? 'Hide video' : 'Hide media'; button.setAttribute('aria-expanded', 'true'); }
    const stream = streamPlayersByThread.get(id);
    if (stream?.player.isConnected && !(mediaByThread.get(id) || []).some((asset) => asset?.kind === 'video')) {
      const play = stream.player.play();
      if (play && typeof play.catch === 'function') play.catch((error) => {
        if (error?.name === 'NotAllowedError') {
          stream.playbackBlocked = true;
          stream.status.textContent = `Streaming from Reddit · press Play in the player${stream.offlineReady ? ' · saved for offline.' : ' · saving offline…'}`;
        } else fallbackFromVideoStream(id, stream, 'Reddit could not restart this stream. Trying the offline video…');
      });
      return;
    }
    if (stream) streamPlayersByThread.delete(id);
    if (!region || !startInlineVideoStream(id, region)) await loadInlineMedia(id);
  }

  function normalizeSubreddit(value) {
    const text = String(value || '').trim();
    const match = text.match(/^(?:https?:\/\/(?:www\.)?reddit\.com)?\/?r\/([a-z0-9_]{2,21})\/?$/i);
    const plain = text.match(/^([a-z0-9_]{2,21})$/i);
    const name = (match && match[1]) || (plain && plain[1]);
    if (!name) throw new Error('Enter a subreddit such as /r/soccer.');
    return name.toLowerCase();
  }

  function installCursor(subreddit, spec, scope, pageInfo) {
    if (typeof pageInfo?.exhausted !== 'boolean') {
      listingPaginationBySubreddit.delete(subreddit);
      return;
    }
    listingPaginationBySubreddit.set(subreddit, {
      scope, spec, cursor: typeof pageInfo.cursor === 'string' && pageInfo.cursor ? pageInfo.cursor : null,
      exhausted: pageInfo.exhausted, stopReason: '', error: '', loading: false, request: 0, unrenderedIds: new Set(),
    });
  }

  async function checkFeed(subreddit, spec) {
    const scope = listingScopeUrl(subreddit, spec.sort, spec.period);
    const page = listingPaginationBySubreddit.get(subreddit);
    const request = subredditRequestSequence;
    const previous = listingBySubreddit.get(subreddit);
    checkingFeed = subreddit;
    lastChecked.set('feed:' + subreddit, Date.now());
    updateListingPagination();
    try {
      const result = await invoke('fetch_subreddit', { subreddit, sort: spec.sort, top_period: spec.period });
      if (!Array.isArray(result?.threads) || !result.diagnostics || request !== subredditRequestSequence ||
          page !== listingPaginationBySubreddit.get(subreddit) || spec !== listingSpecBySubreddit.get(subreddit)) return;
      // The first page replaces the native cursor, including if we've switched tabs.
      installCursor(subreddit, spec, scope, result.listing_page);
      if (activeSubreddit !== subreddit || ui.browsePanel.hidden || redditSearch || activeRedditSearchOperation) return;
      const restore = readingAnchor(ui.list, '.thread-item');
      const old = new Set(previous.map(row => row.id));
      const fresh = new Set(result.threads.map(row => row.id));
      const added = result.threads.filter(row => !old.has(row.id)).length;
      snapshot = mergeSnapshot(result);
      rememberSnapshotThreads(result);
      // Retain already paged rows behind the refreshed first page.
      const rows = [...result.threads, ...previous.filter(row => !fresh.has(row.id))];
      listingBySubreddit.set(subreddit, rows.filter(isSubredditListingThread).map(row => threadCache.get(row.id)));
      persistListings();
      renderList();
      restore();
      requestLinkPreviews(result.threads);
      if (added) toast(added + (added === 1 ? ' new post' : ' new posts') + ' in r/' + subreddit);
    } catch (error) {
      if (activeSubreddit === subreddit && !ui.browsePanel.hidden && !redditSearch) toast('Could not update r/' + subreddit + '. Keeping downloaded posts.');
    } finally {
      checkingFeed = null;
      updateListingPagination();
    }
  }

  function checkOpenView(manual = false) {
    if (!invoke || document.hidden || document.querySelector('dialog[open]')) return;
    if (!manual && (!navigator.onLine || !document.hasFocus() ||
        (document.activeElement?.matches('input,textarea,[contenteditable]') &&
          !(document.activeElement === ui.input && ui.input.value === '/r/' + activeSubreddit)) ||
        !window.getSelection()?.isCollapsed || [...document.querySelectorAll('video,audio')].some(player => !player.paused))) return;
    const due = (kind, id) => {
      const key = kind + ':' + id;
      if (!lastChecked.has(key)) lastChecked.set(key, Date.now());
      return manual || (refreshMinutes[kind] && Date.now() - lastChecked.get(key) >= refreshMinutes[kind] * 60000);
    };
    if (!ui.readerPanel.hidden && !ui.view.hidden && activeId && !postLoadsInFlight.has(activeId) && !pendingId &&
        ui.view.querySelector('.discussion-refresh') && due('comment', activeId)) {
      if (!manual && (hasCachedPostTab(activeId) || libraryState.items.some(item =>
        item.kind === 'post' && item.id === activeId && item.keep_forever))) return;
      void refreshDiscussion(activeId);
    } else if (!ui.browsePanel.hidden && !redditSearch && !activeRedditSearchOperation && !pendingCommunityTransition &&
        !listingPageInFlight.has(activeSubreddit) && !checkingFeed && !bulkMediaRun && due('feed', activeSubreddit)) {
      const spec = listingSpecBySubreddit.get(activeSubreddit);
      if (manual) void browseSubreddit(activeSubreddit, spec);
      else if (spec && listingBySubreddit.get(activeSubreddit)?.some(row => ['browser', 'proxy'].includes(row.source))) {
        void checkFeed(activeSubreddit, spec);
      }
    }
  }

  const rankingOrder = ['new', 'top', 'old', 'controversial', 'best'];
  let offlineRun = null;

  function openOffline() {
    const dialog = $('#offline-dialog');
    $('.header-tools').open = false;
    if (!offlineRun) {
      const subs = $('#offline-subs'), posts = $('#offline-posts');
      subs.replaceChildren();
      posts.replaceChildren();
      const pick = (list, value, title, checked = false) => {
        const label = element('label'), box = element('input');
        box.type = 'checkbox';
        box.value = value;
        box.checked = checked;
        label.append(box, element('span', '', title));
        list.append(label);
      };
      const names = [activeSubreddit, ...preferences.favorites, ...preferences.recent,
        ...libraryState.groups.flatMap(group => group.subreddits)];
      for (const name of new Set(names.filter(Boolean))) pick(subs, name, 'r/' + name);
      const selected = ui.readerPanel.hidden ? null : activeId;
      const seen = new Set();
      const ids = [selected, ...preferences.postTabs.map(t => t.id),
        ...[...ui.list.querySelectorAll('.thread-item')].map(el => el.dataset.threadId)];
      const saved = new Map(libraryState.items.filter(item => item.kind === 'post').map(item => [item.id, item.thread]));
      for (const id of ids.concat([...saved.keys()])) {
        const row = threadCache.get(id) || saved.get(id);
        if (!row || seen.has(id) || !isSubredditListingThread(row)) continue;
        seen.add(id);
        pick(posts, id, row.title, id === selected);
      }
      if (!seen.size) posts.append(element('p', 'small muted', 'Open a feed to choose individual posts.'));
    }
    dialog.showModal();
    dialog.scrollTop = offlineRun ? dialog.scrollHeight : 0;
  }

  // Starting another listing for the same scope invalidates its native cursor.
  // Advance an existing hot feed in place without navigating or moving focus.
  async function offlineListing(name, limit, run) {
    const existing = listingBySubreddit.get(name);
    const scope = listingScopeUrl(name, 'hot', 'day');
    const state = listingPaginationBySubreddit.get(name);
    if (existing?.length && state?.scope === scope && !isExpiredListingCursor(state.error)) {
      for (let i=0; i<4 && !run.stop && existing.length < limit && state.cursor && !state.exhausted; i++) {
        const cursor = state.cursor;
        await loadNextListingPage(name, true);
        if (state !== listingPaginationBySubreddit.get(name) || state.cursor === cursor ||
            listingBySubreddit.get(name).length >= limit) break;
      }
      if (state === listingPaginationBySubreddit.get(name)) return listingBySubreddit.get(name).slice(0, limit);
    }
    let page = await invoke('fetch_subreddit', { subreddit: name, sort: 'hot', top_period: 'day' });
    const rows = new Map();
    for (let i = 0; i < 5; i++) {
      for (const row of page.threads || page.posts || []) {
        if (row.id && isSubredditListingThread(row)) rows.set(row.id, row);
        if (rows.size === limit) break;
      }
      const cursor = page.listing_page?.cursor;
      if (run.stop || rows.size === limit || !cursor || page.listing_page.exhausted || i === 4) break;
      page = await invoke('fetch_listing_page', { scope, cursor });
    }
    return [...rows.values()];
  }

  const missingReplies = thread => !Number.isSafeInteger(thread.comment_count) || thread.comments.length < thread.comment_count;
  async function offlineDiscussion(id, run) {
    // Let an active pass finish before reading its committed snapshot.
    while (commentDownloads.has(id) || discussionRefreshInFlight.has(id) || focusedRepliesInFlight.has(id)) {
      if (run.stop) return;
      await new Promise(resolve => setTimeout(resolve, 60));
    }
    let download = await invoke('fetch_thread', { id, include_media: false });
    let thread = validateThreadDownload(download, id);
    const hint = download.snapshot.media_hints?.[id] || mediaHintsByThread.get(id);
    const canFetch = () => !run.stop && !frozenPost(id) && missingReplies(thread) && ['browser','proxy'].includes(thread.source);
    const adopt = next => {
      const ids = new Set(next.comments.map(c => c.id));
      if (next.id !== id || thread.comments.some(c => !ids.has(c.id))) throw new Error('Incomplete reply snapshot.');
      thread = next;
    };
    try {
      if (!checkedRecently(id)) {
        for (const sort of rankingOrder) {
          if (!canFetch()) break;
          download = await invoke('fetch_comment_listing', { id, sort });
          adopt(validateThreadDownload(download, id));
          if (sort === 'best') recentChecks.set('standard:' + id, Date.now());
        }
      }
      if (run.deep && canFetch() && !checkedRecently(id, true)) {
        const groups = makeCommentTree(thread);
        const owners = [...new Set(download.snapshot.focused_comment_ids || [])]
          .sort((a,b) => (groups.get(b)?.length || 0) - (groups.get(a)?.length || 0)).slice(0, 6);
        let failures = 0;
        for (const owner of owners) {
          if (!canFetch()) break;
          try {
            const page = await invoke('fetch_comment_page', { post_id: id, comment_id: owner });
            adopt(page.thread);
            failures = 0;
          } catch (error) {
            if (String(error).includes('no usable descendants')) continue;
            if (++failures >= 2) throw error;
          }
        }
        if (!run.stop && !failures) recentChecks.set('deep:' + id, Date.now());
      }
    } catch (error) {
      run.issue(thread.title + ' · Additional comments unavailable. ' + explainError(error));
    }
    const count = await invoke('save_offline_post', { id });
    if (!Number.isInteger(count) || count < thread.comments.length) throw new Error('Could not verify the saved discussion.');
    if (activeId === id && !hasCachedPostTab(id) && !ui.readerPanel.hidden) {
      const owners = ownerGeneration(id);
      const result = await invoke('open_cached_thread', { id });
      const section = ui.view.querySelector('#discussion-comments');
      if (activeId === id && section?.dataset.threadId === id && owners === ownerGeneration(id) &&
          !hasCachedPostTab(id) && section.querySelector('.comment-list')) {
        const restore = readingAnchor(section, '.comment-card');
        extendDiscussion(section, acceptThreadDownload(result, id, owners, { refreshing: true, fetchPreviews: false }));
        restore();
      }
    }
    return { thread, hint, count };
  }

  async function offlineLink(thread, hint, run) {
    const id = thread.id;
    const source = eligibleArticleSource(thread);
    let content;
    if (hint && (hint.kind === 'image' ? run.images : hint.kind === 'media' ? run.images || run.video : run.video)) {
      const result = await invoke('fetch_thread', { id, include_media: true });
      if (!result.media?.some(asset => localAssetUrl(asset.url))) throw new Error('No local media was returned.');
      content = 'media';
    } else if (run.articles && !hint && source) {
      const article = await invoke('fetch_link_article', { id, expected_source: source, cached_only: false });
      if (article?.status !== 'loaded' || article.source !== source) throw new Error('Article text unavailable.');
      content = 'article';
    }
    if (!content) return;
    const state = await invoke('save_cached_content', { id, content, collection: 'Offline' });
    if (!state?.saved_item_id) throw new Error('Could not verify the saved file.');
    run.files++;
  }

  async function downloadOffline() {
    if (offlineRun || !invoke) return;
    const report = $('#offline-report'), meter = $('#offline-progress'), issues = $('#offline-errors');
    const chosen = list => [...document.querySelectorAll(list + ' input:checked')];
    const posts = new Map(chosen('#offline-posts').map(box => [box.value, box.parentElement.textContent]));
    const names = new Set();
    try {
      const raw = $('#offline-names').value.split(/[\s,]+/).filter(Boolean);
      for (const name of raw.concat(chosen('#offline-subs').map(box => box.value))) names.add(normalizeSubreddit(name));
    } catch (error) { report.textContent = explainError(error); return; }
    if (!names.size && !posts.size) { report.textContent = 'Choose a subreddit or post first.'; return; }
    if (!navigator.onLine) { report.textContent = 'Reconnect to download.'; return; }
    const limit = Number($('#offline-limit').value);
    const run = { stop: false, deep: $('#offline-depth').value === 'deep', files: 0,
      articles: $('#offline-article').checked, images: $('#offline-images').checked, video: $('#offline-video').checked,
      issue(message) { issues.hidden = false; issues.querySelector('ul').append(element('li', '', message)); } };
    offlineRun = run;
    $('#offline-options').disabled = $('#offline-start').hidden = $('#offline-view').hidden = meter.hidden = issues.hidden = true;
    $('#offline-stop').hidden = false;
    issues.querySelector('ul').replaceChildren();
    let done = 0, failed = 0;
    const saved = new Set(), partial = new Set();
    try {
      for (const name of names) {
        if (run.stop || !navigator.onLine) break;
        report.textContent = 'Fetching r/' + name + '…';
        try {
          const rows = await offlineListing(name, limit, run);
          for (const row of rows) posts.set(row.id, row.title);
          if (rows.length < limit) run.issue('r/' + name + ' returned ' + rows.length + ' posts.');
        } catch (error) { failed++; run.issue('r/' + name + ' · ' + explainError(error)); }
      }
      meter.max = posts.size || 1;
      meter.value = 0;
      meter.hidden = !posts.size;
      for (const [id,title] of posts) {
        if (run.stop || !navigator.onLine) break;
        packingId = id;
        report.textContent = (done + 1) + ' of ' + posts.size + ' · ' + title;
        try {
          const result = await offlineDiscussion(id, run);
          if (!result) break;
          const {thread, count, hint} = result;
          saved.add(id);
          if (!Number.isSafeInteger(thread.comment_count) || count < thread.comment_count) {
            partial.add(id);
            run.issue(title + ' · ' + count + ' of ' + (thread.comment_count ?? 'unknown') + ' comments');
          }
          if (!run.stop) await offlineLink(thread, hint, run);
        } catch (error) { failed++; run.issue(title + (saved.has(id) ? ' · Linked content' : '') + ' · ' + explainError(error)); }
        meter.value = ++done;
      }
      await loadLibraryState({quiet:true});
      const verified = new Set(libraryState.items.map(item => item.id));
      for (const id of saved) if (!verified.has(id)) {
        saved.delete(id);
        partial.delete(id);
        failed++;
        run.issue(posts.get(id) + ' · No longer in the local Library.');
      }
      report.textContent = (run.stop || !navigator.onLine ? 'Stopped · ' : '') + saved.size + ' of ' + posts.size + ' posts offline' +
        (partial.size ? ' · ' + partial.size + ' with partial comments' : '') +
        (run.files ? ' · ' + run.files + ' linked items' : '') + (failed ? ' · ' + failed + ' failed' : '');
    } finally {
      packingId = offlineRun = null;
      $('#offline-start').hidden = $('#offline-options').disabled = false;
      $('#offline-stop').hidden = true;
      $('#offline-view').hidden = !saved.size;
      if (!$('#offline-dialog').open) toast(report.textContent);
    }
  }

  function bindOffline() {
    $('#offline-open').onclick = $('#offline-library').onclick = openOffline;
    $('#offline-close').onclick = () => $('#offline-dialog').close();
    $('#offline-view').onclick = () => { $('#offline-dialog').close(); setTab('library'); };
    $('#offline-start').onclick = () => void downloadOffline().catch(error => { $('#offline-report').textContent = explainError(error); });
    $('#offline-stop').onclick = () => {
      if (offlineRun) offlineRun.stop = true;
      $('#offline-report').textContent = 'Stopping after this request…';
    };
  }

  function bindRefresh() {
    const auto = $('#auto-replies');
    try { auto.checked = localStorage.getItem('hrungnir.auto-replies') !== 'off'; } catch {}
    auto.onchange = () => {
      try { localStorage.setItem('hrungnir.auto-replies', auto.checked ? 'on' : 'off'); } catch {}
      const section = ui.view.querySelector('#discussion-comments');
      if (section && auto.checked) scheduleRankings(section);
    };
    for (const kind of Object.keys(refreshMinutes)) {
      const select = $('#' + kind + '-refresh-minutes');
      const key = 'hrungnir.refresh.' + kind;
      const choices = [0, 1, 5, 10, 15, 30, 60];
      for (const n of choices) select.add(new Option(n ? n + ' min' : 'Off', String(n)));
      try {
        const saved = localStorage.getItem(key);
        if (saved !== null && choices.includes(Number(saved))) refreshMinutes[kind] = Number(saved);
      } catch (_) { /* Session settings still work. */ }
      select.value = String(refreshMinutes[kind]);
      select.onchange = () => {
        refreshMinutes[kind] = Number(select.value);
        try { localStorage.setItem(key, select.value); } catch (_) { /* Session only. */ }
      };
    }
    window.setInterval(() => checkOpenView(), 15000);
    window.addEventListener('focus', () => checkOpenView());
    window.addEventListener('online', () => checkOpenView());
    document.addEventListener('visibilitychange', () => checkOpenView());
  }

  async function browseSubreddit(rawValue = ui.input.value, {
    publicHome = false, sort = publicHome ? 'hot' : preferences.postSort, period = preferences.topPeriod,
  } = {}) {
    hideBrowseMatches();
    let subreddit;
    try { subreddit = normalizeSubreddit(rawValue); }
    catch (error) { setFeedback(explainError(error), true); ui.input.focus(); return; }
    const listingScroll = scrollView === `browse:${subreddit}` ? window.scrollY : (viewScrollPositions.get(`browse:${subreddit}`) || 0);
    const searchDraftAtStart = ui.cacheSearch.value;
    const restoreInputFocus = [ui.input, ui.browse, ui.browseRefresh].includes(document.activeElement);
    const spec = { sort, period, publicHome };
    const scope = listingScopeUrl(subreddit, sort, period);
    const previousPage = listingPaginationBySubreddit.get(subreddit);
    ui.input.value = `/r/${subreddit}`;
    cancelRedditSearch();
    window.clearTimeout(cacheSearchTimer);
    cacheSearchSequence++;
    resetCacheSearchPopover();
    const transition = ++operationSequence;
    const request = ++subredditRequestSequence;
    const community = { transition, visit: searchVisitGeneration, viewAtStart: scrollView, outgoingSearch: redditSearch };
    pendingCommunityTransition = community;
    const startedAt = performance.now();
    ui.list.setAttribute('aria-busy', 'true');
    if (bulkMediaRun) bulkMediaRun.cancelled = true;
    updateFetchAllMediaControl();
    ui.browse.disabled = true;
    ui.browseRefresh.disabled = true;
    ui.input.disabled = true;
    ui.postSort.disabled = true;
    ui.topPeriod.disabled = true;
    renderSortControls();
    updateListingPagination();
    setFeedback(`Fetching posts from /r/${subreddit}…`, false, null, null, community);
    setStatus(`Fetching /r/${subreddit}…`, '', community);
    startOperationProgress('Fetching subreddit posts', transition, community);
    let failedRequest = false;
    try {
      const result = await invoke('fetch_subreddit', { subreddit, sort, top_period: period });
      if (!result || !Array.isArray(result.threads) || !result.diagnostics) throw new Error('Native command returned an invalid Snapshot.');
      const pageInfo = result.listing_page;
      if (request !== subredditRequestSequence || !communityOwnsView(community)) {
        // Native already cached these rows. Its successful first page replaces
        // the cursor generation for this exact scope, even when exhausted.
        // Keep the accumulated rows and don't retire a subsequently installed page.
        if (typeof pageInfo?.exhausted === 'boolean' && previousPage?.scope === scope
          && listingPaginationBySubreddit.get(subreddit) === previousPage && previousPage.cursor) {
          previousPage.cursor = null;
          previousPage.request++;
          previousPage.loading = false;
          previousPage.restoreLoadMoreFocus = false;
          previousPage.error = 'Listing cursor expired; refresh the listing.';
          updateListingPagination();
        }
        return;
      }
      // setTab can clear owned progress when installing the new view.
      const announceFeedback = feedbackOwner === community;
      const announceStatus = statusOwner === community;
      snapshot = mergeSnapshot(result);
      rememberSnapshotThreads(result);
      redditSearch = null;
      pendingId = null;
      activeSubreddit = subreddit;
      if (!publicHome) preferences.lastSubreddit = subreddit;
      installSourceListing(subreddit, result.threads, spec);
      lastChecked.set('feed:' + subreddit, Date.now());
      installCursor(subreddit, spec, scope, pageInfo);
      if (!publicHome) recordRecent(subreddit);
      else renderSubreddits();
      const targetScroll = scrollView === `browse:${subreddit}` ? window.scrollY : listingScroll;
      setTab('browse');
      if (ui.cacheSearch.value === searchDraftAtStart) {
        ui.cacheSearch.value = '';
        ui.cacheSearchClear.disabled = true;
        ui.cacheSearchClear.hidden = true;
      }
      refreshDiagnostics(snapshot);
      renderList();
      window.scrollTo(0, targetScroll);
      renderPostTabs();
      requestLinkPreviews(result.threads);
      if (ui.cacheSearch.value.trim()) scheduleCacheSearch(0);
      const elapsed = performance.now() - startedAt;
      recordClientEvent('source_fetch', elapsed, result.threads.length);
      if (transition === operationSequence) {
        if (announceFeedback) setFeedback('');
        if (announceStatus) setStatus(`/r/${subreddit} · ${result.threads.length} posts`, 'ready');
      }
    } catch (error) {
      if (request === subredditRequestSequence && communityOwnsView(community)) {
        failedRequest = true;
        recordClientEvent('source_fetch', performance.now() - startedAt, 0);
        const details = explainError(error);
        const unsupportedAllRedirect = subreddit === 'all' && /redirect/i.test(details);
        const message = unsupportedAllRedirect
          ? 'r/all redirects to a different feed. This reader does not follow that redirect. Choose a specific subreddit or use Reddit search.'
          : `Could not fetch /r/${subreddit}. Your current listing and reader remain available. ${details}${sourceTrustFailureHint()}`;
        const useSearch = unsupportedAllRedirect ? {
          label: 'Use Reddit search',
          onClick: () => {
            $('#search-scope').value = 'all';
            $('#search-smart').disabled = false;
            ui.cacheSearch.focus();
          },
        } : null;
        if (feedbackOwner === community) setFeedback(message, true, unsupportedAllRedirect ? null : () => void browseSubreddit(`/r/${subreddit}`, spec), useSearch);
        if (statusOwner === community) setStatus(unsupportedAllRedirect ? 'r/all listing unavailable' : `Fetch failed · /r/${subreddit}`, 'error');
      }
    } finally {
      stopOperationProgress(transition);
      if (request === subredditRequestSequence) {
        // The latest fetch releases its form even after losing its view.
        pendingCommunityTransition = null;
        ui.browse.disabled = false;
        ui.browseRefresh.disabled = false;
        ui.input.disabled = false;
        // A newer search can own the list independently of the community form.
        if (!activeRedditSearchOperation) {
          ui.postSort.disabled = !invoke || Boolean(redditSearch?.cached);
          ui.topPeriod.disabled = !invoke || Boolean(redditSearch?.cached);
          renderSortControls();
          ui.list.inert = false;
          ui.list.removeAttribute('aria-busy');
          updateFetchAllMediaControl();
        }
        updateListingPagination();
        if (failedRequest && communityOwnsView(community) && restoreInputFocus
          && [document.body, ui.input, ui.browse, ui.browseRefresh].includes(document.activeElement)) ui.input.focus();
      }
    }
  }

  function searchCommunity() {
    return ['subreddit', 'feed'].includes($('#search-scope').value) ? activeSubreddit : null;
  }

  async function interactiveSearch(query, subreddit) {
    if (!query) {
      ui.cacheSearch.focus();
      setFeedback('Enter words to search for on DuckDuckGo.', true);
      return;
    }
    try {
      const label = await invoke('interactive_search', { query, subreddit });
      const back = $('#search-web-back');
      back.dataset.window = label;
      back.hidden = false;
    }
    catch (error) { toast(`Could not open DuckDuckGo. ${explainError(error)}`); }
  }

  async function searchWeb(query, subreddit) {
    if (!query) {
      ui.cacheSearch.focus();
      setFeedback('Enter words to search for on DuckDuckGo.', true);
      return;
    }
    if (activeRedditSearchOperation) return;
    await searchReddit(query, 'relevance', 'all', false, { web: true, subreddit });
    if (redditSearch?.web && redditSearch.query === query && !ui.browsePanel.hidden) focusFirstListing();
  }

  async function searchReddit(query, sort, period, smart = $('#search-smart').checked, original = null) {
    const normalizedQuery = String(query || '').trim();
    if (!normalizedQuery) {
      setFeedback('Enter a search term to search Reddit.', true);
      ui.cacheSearch.focus();
      return;
    }
    const validSort = ['relevance', 'new', 'top', 'comments'].includes(sort) ? sort : 'relevance';
    const validPeriod = ['hour', 'day', 'week', 'month', 'year', 'all'].includes(period) ? period : 'all';
    const subreddit = original ? original.subreddit : searchCommunity();
    const feed = original ? original.feed : ['feed', 'popular'].includes($('#search-scope').value);
    if (feed && !subreddit && !original && $('#search-scope').value === 'feed') {
      setFeedback('Choose a community before searching its live feed.', true);
      return;
    }
    const cached = original ? original.cached : $('#search-scope').value === 'cache';
    const web = Boolean(original?.web);
    const interactive = {
      label: 'Open interactive DuckDuckGo',
      onClick: () => void interactiveSearch(normalizedQuery, subreddit),
    };
    const restartVisit = original?.restartVisit;
    const ownsVisit = () => restartVisit === undefined || (restartVisit === searchVisitGeneration && !ui.browsePanel.hidden);
    const sourceLabel = web ? 'DuckDuckGo' : cached ? 'downloaded posts' : feed ? `live ${subreddit ? 'r/' + subreddit : 'Popular'} feed` : 'Reddit';
    cancelCacheSearch({ hide: true });
    retireSearchPageFlight();
    const transition = ++operationSequence;
    const request = ++redditSearchSequence;
    const operation = { request, transition, restartVisit };
    activeRedditSearchOperation = operation;
    const startedAt = performance.now();
    if (bulkMediaRun) {
      bulkMediaRun.cancelled = true;
      ui.fetchAllMediaStatus.textContent = 'Cancelling after current downloads…';
    }
    setCacheSearchPanel(false);
    ui.cacheSearchSubmit.disabled = true;
    ui.postSort.disabled = true;
    ui.topPeriod.disabled = true;
    ui.list.inert = true;
    ui.list.setAttribute('aria-busy', 'true');
    renderSortControls();
    updateListingPagination();
    updateFetchAllMediaControl();
    if (restartVisit === undefined) {
      setFeedback(`Searching ${sourceLabel} for “${normalizedQuery}”…`);
      setStatus(`Searching ${sourceLabel} · ${normalizedQuery}`);
      startOperationProgress(`Searching ${sourceLabel}`, transition);
    }
    try {
      const result = web ? await invoke('search_web', { query: normalizedQuery, subreddit })
        : cached ? await invoke('search_cache', { query: normalizedQuery, subreddit: null, limit: 100 })
        : feed ? await invoke('search_feed', { query: normalizedQuery, subreddit: subreddit || 'popular' })
        : await invoke('search_reddit', {
        query: normalizedQuery,
        subreddit,
        sort: validSort,
        period: validPeriod,
        smart,
      });
      if (request !== redditSearchSequence || transition !== operationSequence || !ownsVisit()) return;
      if (web) {
        if (!Array.isArray(result)) throw new Error('Invalid DuckDuckGo results.');
        const hits = result.map(row => {
          const link = validateAppLink(row?.link);
          if (link?.kind !== 'post' || (subreddit && link.subreddit !== subreddit.toLowerCase())) {
            throw new Error('Invalid discussion in search results.');
          }
          return { ...row, link, id: link.id, subreddit: link.subreddit };
        });
        redditSearch = { web: true, query: normalizedQuery, subreddit, hits, threads: [], sort: 'relevance', period: 'all' };
      } else if (cached) {
        if (!Array.isArray(result)) throw new Error('Native downloaded search returned an invalid result.');
        redditSearch = { query: normalizedQuery, cached: true, hits: result, threads: [], sort: 'relevance', period: 'all' };
      } else {
        if (!result || !Array.isArray(result.threads) || !result.diagnostics) throw new Error('Native Reddit search returned an invalid Snapshot.');
        const scanned = result.diagnostics.feed_scanned;
        if (feed && (!Number.isSafeInteger(scanned) || scanned < result.threads.length)) throw new Error('Invalid live feed count.');
        snapshot = mergeSnapshot(result);
        for (const thread of result.threads) unavailableThreadIds.delete(thread.id);
        rememberSnapshotThreads(result);
        redditSearch = { query: normalizedQuery, subreddit, feed, scanned, sort: validSort, period: validPeriod, smart, threads: result.threads.slice(), search_page: normalizeSearchPage(result.search_page), searchPageError: '' };
      }
      const focusResults = restartVisit !== undefined && document.activeElement === ui.listingLoadMore && !redditSearch.search_page;
      pendingId = null;
      operation.restartVisit = undefined;
      setTab('browse');
      refreshDiagnostics(snapshot);
      renderList();
      if (focusResults) $('#current-subreddit').focus({ preventScroll: true });
      renderPostTabs();
      if (!cached && !web) requestLinkPreviews(result.threads);
      const elapsed = performance.now() - startedAt;
      const count = cached || web ? result.length : result.threads.length;
      recordClientEvent(cached ? 'cache_search' : 'source_fetch', elapsed, count);
      if (web && !count) setFeedback('No matching Reddit discussions on this results page.', false, null, interactive);
      else setFeedback('');
      if (!bulkMediaRun || bulkMediaRun.cancelled) ui.fetchAllMediaStatus.textContent = '';
      setStatus(`${sourceLabel} · ${count} posts · ${formatElapsed(elapsed)}`, 'ready');
    } catch (error) {
      if (request === redditSearchSequence && transition === operationSequence && ownsVisit()) {
        recordClientEvent('source_fetch', performance.now() - startedAt, 0);
        if (restartVisit !== undefined) {
          redditSearch.restartError = `Could not restart search. ${explainError(error)}`;
        } else {
          const message = explainError(error);
          if (web) {
            setFeedback(`Could not search DuckDuckGo. ${message}`, true, null, interactive);
            setStatus('DuckDuckGo search unavailable', 'error');
            return;
          }
          const denied = !cached && /HTTP (403|429)\b/.test(message);
          const fallback = denied ? {
            label: 'Search all downloaded posts',
            onClick: () => {
              ui.cacheSearch.value = normalizedQuery;
              $('#search-scope').value = 'cache';
              $('#search-smart').disabled = true;
              void searchReddit(normalizedQuery, 'relevance', 'all', false);
            },
          } : null;
          setFeedback(`Could not search ${sourceLabel} for “${normalizedQuery}”. ${message}${cached || denied ? '' : sourceTrustFailureHint()}`, true,
            () => void searchReddit(normalizedQuery, validSort, validPeriod, smart, { subreddit, cached, feed }), fallback);
          if (denied) {
            if (!feed && /HTTP 403\b/.test(message)) {
              const scan = element('button', 'button secondary search-live-feed', `Search live ${subreddit ? 'r/' + subreddit : 'Popular'} feed`);
              scan.type = 'button';
              scan.addEventListener('click', () => {
                ui.cacheSearch.value = normalizedQuery;
                $('#search-scope').value = subreddit ? 'feed' : 'popular';
                $('#search-smart').disabled = true;
                void searchReddit(normalizedQuery, 'relevance', 'all', false, { subreddit, cached: false, feed: true });
              });
              ui.feedback.append(scan);
            }
            const web = element('button', 'button secondary search-web', 'Search Reddit via DuckDuckGo');
            web.type = 'button';
            web.addEventListener('click', () => void interactiveSearch(normalizedQuery, subreddit));
            ui.feedback.append(web);
          }
        }
        if (restartVisit === undefined) {
          setStatus('Reddit search failed', 'error');
          // A tall sticky search bar can otherwise cover the recovery buttons.
          // Only a user-submitted search moves the viewport, never page loading.
          const header = document.querySelector('.masthead').getBoundingClientRect();
          if (!ui.feedback.hidden && ui.feedback.getBoundingClientRect().top < header.bottom) {
            ui.feedback.scrollIntoView({ block: 'start' });
          }
        }
      }
    } finally {
      stopOperationProgress(transition);
      if (activeRedditSearchOperation === operation) {
        activeRedditSearchOperation = null;
        ui.cacheSearchSubmit.disabled = false;
        ui.postSort.disabled = Boolean(redditSearch?.cached);
        ui.topPeriod.disabled = Boolean(redditSearch?.cached);
        renderSortControls();
        ui.list.inert = false;
        ui.list.removeAttribute('aria-busy');
        updateListingPagination();
        updateFetchAllMediaControl();
      }
    }
  }

  function normalizeSearchPage(page) {
    if (!page || typeof page.exhausted !== 'boolean') return null;
    if (page.exhausted) return page.cursor == null ? { cursor: null, exhausted: true } : null;
    return typeof page.cursor === 'string' && /^[a-f0-9]{32}$/.test(page.cursor) ? { cursor: page.cursor, exhausted: false } : null;
  }

  function validateSearchPageRows(posts, subreddit) {
    if (!Array.isArray(posts) || posts.length > 25) return false;
    const seen = new Set();
    const empty = (value) => Array.isArray(value) && value.length === 0;
    return posts.every((row) => {
      if (!row || typeof row.id !== 'string' || !/^t3_[A-Za-z0-9]+$/.test(row.id) || typeof row.subreddit !== 'string' || !/^[a-z0-9_]{2,21}$/i.test(row.subreddit) ||
          (subreddit && row.subreddit.toLowerCase() !== subreddit.toLowerCase()) ||
          typeof row.title !== 'string' || !row.title.trim() || row.body !== '' || row.captured_at !== 0 ||
          !empty(row.comments) || !empty(row.missing) || !empty(row.media_urls) ||
          row.comments_status !== 'not_loaded' || row.source !== 'proxy' ||
          row.thumbnail_url != null || row.flair != null || row.comment_count != null ||
          typeof row.permalink !== 'string' || row.link_url !== row.permalink) return false;
      const id = row.id.toLowerCase();
      if (seen.has(id)) return false;
      let url;
      try { url = new URL(row.permalink); } catch (_) { return false; }
      const route = url.pathname.match(/^\/r\/([^/]+)\/comments\/([^/]+)(?:\/|$)/);
      if (url.origin !== 'https://www.reddit.com' || url.username || url.password || url.search || url.hash ||
          !route || route[1] !== row.subreddit || `t3_${route[2]}` !== row.id) return false;
      seen.add(id);
      return true;
    });
  }

  async function loadMoreSearchResults() {
    const search = redditSearch;
    if (!search || search.cached || !invoke || ui.browsePanel.hidden || searchPaginationBlocked(search)) return;
    if (search.searchPageError === 'Search cursor expired; start the search again') {
      search.restartError = '';
      void searchReddit(search.query, search.sort, search.period, search.smart, { ...search, restartVisit: searchVisitGeneration });
      return;
    }
    if (!search.search_page || search.search_page.exhausted || typeof search.search_page.cursor !== 'string') return;
    const visit = searchVisitGeneration;
    const operation = operationSequence;
    const request = ++redditSearchSequence;
    const cursor = search.search_page.cursor;
    const flight = { search, visit, operation, request };
    const ownsView = () => !flight.retired && searchPageFlight === flight && visit === searchVisitGeneration && operation === operationSequence && search === redditSearch && request === redditSearchSequence && !activeRedditSearchOperation;
    searchPageFlight = flight;
    updateListingPagination();
    let received = false;
    let pageError = '';
    try {
      const result = await invoke('fetch_search_page', {
        query: search.query, subreddit: search.subreddit, sort: search.sort, period: search.period, cursor,
      });
      received = true;
      if (!ownsView()) return;
      const next = normalizeSearchPage(result?.search_page);
      if (!next || next.cursor === cursor || !validateSearchPageRows(result.posts, search.subreddit)) {
        throw new Error('Native Reddit search page returned an invalid result.');
      }
      const existing = new Map(search.threads.map((thread) => [thread.id.toLowerCase(), thread.id]));
      const posts = result.posts.filter((thread) => !existing.has(thread.id.toLowerCase()) || existing.get(thread.id.toLowerCase()) === thread.id);
      const snapshotThreads = new Map((snapshot?.threads || []).map((thread) => [thread.id, thread]));
      const merges = posts.map((thread) => {
        const cached = threadCache.get(thread.id) || snapshotThreads.get(thread.id);
        if (!cached) return thread;
        // Continuations have only a title and permalink, not refreshed post data.
        return { ...thread, ...cached, title: thread.title, permalink: thread.permalink, link_url: cached.link_url };
      });
      const appended = merges.filter((thread) => !existing.has(thread.id.toLowerCase()));
      const nextThreads = search.threads.concat(appended);
      window.communityDirectory.observe(merges);
      for (const thread of merges) snapshotThreads.set(thread.id, thread);
      snapshot = { ...snapshot, threads: [...snapshotThreads.values()] };
      for (const thread of merges) {
        threadCache.set(thread.id, thread);
        unavailableThreadIds.delete(thread.id);
      }
      const focusTerminalStatus = next.exhausted && document.activeElement === ui.listingLoadMore;
      search.threads = nextThreads;
      search.search_page = next;
      search.searchPageError = '';
      if (appended.length) requestLinkPreviews(appended);
      renderList({ appendOnly: true, appendedIds: new Set(appended.map((thread) => thread.id)) });
      updateListingPagination();
      if (focusTerminalStatus) ui.listingPaginationStatus.focus({ preventScroll: true });
    } catch (error) {
      pageError = explainError(error);
      if (ownsView()) search.searchPageError = received ? 'Search cursor expired; start the search again' : pageError;
    } finally {
      if (searchPageFlight === flight) {
        if (!ownsView() && (received || pageError === 'Search cursor expired; start the search again')) {
          search.searchPageError = 'Search cursor expired; start the search again';
        }
        searchPageFlight = null;
        updateListingPagination();
      }
    }
  }

  function retireSearchPageFlight() {
    if (searchPageFlight) searchPageFlight.retired = true;
  }

  function cancelRedditSearch({ clearFeedback = false } = {}) {
    redditSearchSequence++;
    retireSearchPageFlight();
    const operation = activeRedditSearchOperation;
    activeRedditSearchOperation = null;
    if (!operation) return;
    const ownedCurrentStatus = operation.transition === operationSequence;
    if (ownedCurrentStatus) operationSequence++;
    stopOperationProgress(operation.transition);
    ui.cacheSearchSubmit.disabled = false;
    ui.postSort.disabled = false;
    ui.topPeriod.disabled = false;
    ui.list.inert = false;
    ui.list.removeAttribute('aria-busy');
    updateListingPagination();
    updateFetchAllMediaControl();
    if (clearFeedback && ownedCurrentStatus) {
      setFeedback('');
      setStatus('Ready', 'ready');
    }
  }

  function renderCacheSearchResults(rows, query, results = ui.cacheSearchResults, web = false) {
    const suggestions = results === ui.cacheSearchResults;
    const target = suggestions ? ui.cacheSearchList : results;
    target.replaceChildren();
    if (suggestions) {
      ui.cacheSearchList.setAttribute('aria-busy', 'false');
      ui.cacheSearchStatus.textContent = '';
      ui.cacheSearchStatus.hidden = true;
      ui.cacheSearchStatus.classList.remove('error');
      ui.cacheSearchRetry.hidden = true;
      ui.cacheSearchRetry.disabled = false;
    }
    if (!query) {
      if (suggestions) setCacheSearchPanel(false);
      return;
    }
    if (!rows.length) {
      const message = web ? 'Try fewer words or a broader community scope.' : `No downloaded matches for “${query}”. Try fewer words or search All Reddit.`;
      if (suggestions) {
        ui.cacheSearchStatus.textContent = message;
        ui.cacheSearchStatus.hidden = false;
        setCacheSearchPanel(true);
      } else {
        target.append(element('p', 'cache-search-empty muted', message));
      }
      return;
    }
    for (const row of rows.slice(0, results === ui.cacheSearchResults ? 50 : 100)) {
      if (!row || typeof row.id !== 'string' || !/^t3_[A-Za-z0-9_]+$/.test(row.id)) continue;
      const hit = element('button', 'cache-search-hit');
      if (web) hit.classList.add('web-search-hit');
      hit.type = 'button';
      hit.dataset.threadId = row.id;
      if (typeof row.comment_id === 'string' && /^t1_[A-Za-z0-9_]+$/.test(row.comment_id)) hit.dataset.commentId = row.comment_id;
      if (suggestions) hit.setAttribute('role', 'option');
      const title = element('span', 'cache-search-title', typeof row.title === 'string' ? row.title : row.id);
      const metadata = element('span', 'cache-search-meta');
      metadata.append(element('span', 'cache-search-subreddit', `r/${typeof row.subreddit === 'string' ? row.subreddit : 'unknown'}`));
      if (web) metadata.append(element('span', 'cache-search-comment-hit', 'Open post and comments'));
      else if (row.comment_id) metadata.append(element('span', 'cache-search-comment-hit', 'Comment match'));
      hit.append(title, metadata);
      if (typeof row.snippet === 'string' && row.snippet) hit.append(element('span', 'cache-search-snippet', row.snippet.slice(0, 320)));
      if (web) hit.addEventListener('click', () => void handleAppLink(row.link));
      else hit.addEventListener('click', () => void openCachedSearchHit({
        id: row.id,
        comment_id: typeof row.comment_id === 'string' ? row.comment_id : null,
      }));
      hit.addEventListener('keydown', (event) => {
        if (event.key !== 'Enter') return;
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat) return;
        keyboardNavigationSequence++;
        void openKeyboardPost(hit);
      });
      target.append(hit);
    }
    if (!target.childElementCount) {
      const message = 'No downloaded matches.';
      if (suggestions) {
        ui.cacheSearchStatus.textContent = message;
        ui.cacheSearchStatus.hidden = false;
      } else {
        target.append(element('p', 'cache-search-empty muted', message));
      }
    }
    if (suggestions) {
      if (target.childElementCount) {
        ui.cacheSearchStatus.textContent = 'Downloaded matches on this device.';
        ui.cacheSearchStatus.hidden = false;
      }
      setCacheSearchPanel(true);
    }
  }

  function cancelCacheSearch({ hide = false } = {}) {
    window.clearTimeout(cacheSearchTimer);
    cacheSearchSequence++;
    if (hide) {
      resetCacheSearchPopover();
    }
  }

  function clearSearch({ focus = false } = {}) {
    cancelCacheSearch({ hide: true });
    ui.cacheSearch.value = '';
    ui.cacheSearchClear.disabled = true;
    ui.cacheSearchClear.hidden = true;
    cancelRedditSearch();
    const displayedSearch = redditSearch && !ui.browsePanel.hidden;
    redditSearch = null;
    // Dismissing displayed results changes the Browse visit, even with no search IPC.
    if (displayedSearch) setTab('browse', false);
    setFeedback('');
    renderList();
    setStatus('Search cleared', 'ready');
    if (focus) ui.cacheSearch.focus();
  }

  function communityShortcut(query) {
    return /^(?:r\s+|\/?r\/)([a-z0-9_]{2,21})\/?$/i.exec(query)?.[1].toLowerCase();
  }

  function hideBrowseMatches() {
    $('#browse-matches').hidden = true;
    ui.input.setAttribute('aria-expanded', 'false');
  }

  function suggestCommunities(input, limit) {
    const header = input === ui.cacheSearch;
    const box = $(header ? '#community-matches' : '#browse-matches');
    const text = input.value.trim();
    const matches = window.communityDirectory.lookup(text, preferences.favorites, preferences.recent, limit);
    const shortcut = header && communityShortcut(text);
    const hits = matches.filter(hit => hit.name.toLowerCase() !== shortcut);
    box.replaceChildren(...hits.map(({name, reason}) => {
      const option = element('button', 'community-hit', 'r/' + name);
      option.type = 'button';
      option.setAttribute('role', 'option');
      if (reason) option.append(element('span', 'small', reason));
      option.addEventListener('click', () => {
        if (header) {
          ui.cacheSearch.value = 'r/' + name;
          void submitHeaderSearch();
        } else void browseSubreddit(name);
      });
      return option;
    }));
    box.hidden = !hits.length;
    if (!header) input.setAttribute('aria-expanded', String(!box.hidden));
    else if (!box.hidden) setCacheSearchPanel(true);
    return matches[0]?.name.toLowerCase() === shortcut;
  }

  function bindDirectory() {
    let lastSync = 0;
    function syncNames() {
      if (document.hidden || Date.now() - lastSync < 15 * 60 * 1000) return;
      lastSync = Date.now();
      void invoke('community_directory').then(names => window.communityDirectory.replaceRemote(names))
        .catch(() => { /* Keep the last good directory while disconnected. */ });
    }
    syncNames();
    document.addEventListener('visibilitychange', syncNames);
    window.setInterval(syncNames, 15 * 60 * 1000);
    ui.input.addEventListener('input', () => suggestCommunities(ui.input, 7));
    ui.input.addEventListener('keydown', event => {
      if ($('#browse-matches').hidden) return;
      if (event.key === 'Escape') { event.preventDefault(); hideBrowseMatches(); }
      if (event.key === 'ArrowDown') { event.preventDefault(); $('#browse-matches button')?.focus(); }
    });
    document.addEventListener('pointerdown', event => {
      if (!event.target.closest('.subreddit-fetch-section')) hideBrowseMatches();
    });
    for (const box of [$('#browse-matches'), $('#community-matches')]) {
      box.addEventListener('keydown', event => {
        const header = box.id === 'community-matches';
        const input = header ? ui.cacheSearch : ui.input;
        if (event.key === 'Escape') {
          event.preventDefault(); event.stopPropagation();
          if (header) cancelCacheSearch({hide:true}); else hideBrowseMatches();
          input.focus();
        } else if (['ArrowDown','ArrowUp','j','k'].includes(event.key)) {
          event.preventDefault();
          if (event.key === 'ArrowUp' || event.key === 'k') (event.target.previousElementSibling || input).focus();
          else (event.target.nextElementSibling || (header && ui.cacheSearchList.firstElementChild) || event.target).focus();
        }
      });
    }
  }

  function scheduleCacheSearch(delay = 150) {
    const query = ui.cacheSearch.value.trim();
    const scope = $('#search-scope').value;
    const subreddit = searchCommunity();
    const request = ++cacheSearchSequence;
    window.clearTimeout(cacheSearchTimer);
    ui.cacheSearchClear.disabled = !ui.cacheSearch.value;
    if (!query) {
      resetCacheSearchPopover();
      return;
    }
    resetCacheSearchPopover();
    const community = communityShortcut(query);
    const command = /^(?:r\s+|\/?r\/)/i.test(query);
    const exact = (command || scope === 'all') && suggestCommunities(ui.cacheSearch, command ? 7 : 3);
    if (community) {
      const visit = element('button', 'cache-search-hit', 'Go to r/' + community);
      visit.type = 'button';
      visit.setAttribute('role', 'option');
      visit.addEventListener('click', () => void submitHeaderSearch());
      ui.cacheSearchList.replaceChildren(visit);
      ui.cacheSearchResults.classList.toggle('exact-community', !!exact);
      setCacheSearchPanel(true);
      return;
    }
    if (command) return;
    cacheSearchTimer = window.setTimeout(async () => {
      ui.cacheSearchList.replaceChildren();
      ui.cacheSearchList.setAttribute('aria-busy', 'true');
      ui.cacheSearchStatus.textContent = 'Searching downloaded posts…';
      ui.cacheSearchStatus.hidden = false;
      ui.cacheSearchStatus.classList.remove('error');
      ui.cacheSearchRetry.hidden = true;
      ui.cacheSearchRetry.disabled = true;
      setCacheSearchPanel(true);
      const isCurrent = () => request === cacheSearchSequence
        && query === ui.cacheSearch.value.trim()
        && scope === $('#search-scope').value
        && (scope !== 'subreddit' || subreddit === activeSubreddit);
      try {
        const rows = await invoke('search_cache', { query, subreddit, limit: 50 });
        if (!isCurrent()) return;
        if (!Array.isArray(rows)) throw new Error('Native cache search returned an invalid result.');
        renderCacheSearchResults(rows.slice(0, 50), query);
      } catch (error) {
        if (!isCurrent()) return;
        ui.cacheSearchList.setAttribute('aria-busy', 'false');
        ui.cacheSearchStatus.textContent = `Downloaded search failed. ${explainError(error)}`;
        ui.cacheSearchStatus.classList.add('error');
        ui.cacheSearchStatus.hidden = false;
        ui.cacheSearchRetry.hidden = false;
        ui.cacheSearchRetry.disabled = false;
        setCacheSearchPanel(true);
      } finally {
        if (request === cacheSearchSequence) {
          ui.cacheSearchList.setAttribute('aria-busy', 'false');
          ui.cacheSearchRetry.disabled = false;
        }
      }
    }, delay);
  }

  async function loadPostCacheSettings() {
    if (cacheSettingsDirty) return;
    const request = ++cacheSettingsSequence;
    const editAtStart = cacheSettingsEditSequence;
    ui.cacheSettingsStatus.textContent = 'Loading linked content lifetime…';
    try {
      const result = await invoke('get_cache_settings');
      const hours = Number(result && result.post_cache_hours);
      if (!Number.isInteger(hours) || hours < 1 || hours > 8760) throw new Error('Linked content lifetime is outside the allowed range.');
      if (request !== cacheSettingsSequence || editAtStart !== cacheSettingsEditSequence || cacheSettingsDirty) return;
      ui.postCacheHours.value = String(hours);
      ui.cacheSettingsStatus.textContent = `Saved · ${hours} hour${hours === 1 ? '' : 's'}.`;
    } catch (error) {
      if (request === cacheSettingsSequence && editAtStart === cacheSettingsEditSequence && !cacheSettingsDirty) {
        ui.cacheSettingsStatus.textContent = `Could not load the saved setting. ${explainError(error)}`;
      }
    }
  }

  function applyCacheMembershipSnapshot(result) {
    if (!result || !Array.isArray(result.threads) || !result.diagnostics) throw new Error('Native command returned an invalid Snapshot.');
    snapshot = mergeSnapshot(result);
    const available = new Set(result.threads.map((thread) => thread.id));
    for (const tab of preferences.postTabs) {
      if (available.has(tab.id)) unavailableThreadIds.delete(tab.id);
      else unavailableThreadIds.add(tab.id);
    }
    for (const [subreddit, listing] of listingBySubreddit) {
      listingBySubreddit.set(subreddit, listing.filter((thread) => available.has(thread.id)));
    }
    for (const subreddit of Object.keys(preferences.listings)) {
      preferences.listings[subreddit] = preferences.listings[subreddit].filter((id) => available.has(id));
    }
    savePreferences();
    renderPostTabs();
    draw();
    requestLinkPreviews(result.threads);
    return available;
  }

  async function refreshCacheMembership() {
    const result = await invoke('snapshot');
    return applyCacheMembershipSnapshot(result);
  }

  async function applyPostCacheSettings() {
    const hours = Number(ui.postCacheHours.value);
    if (!Number.isInteger(hours) || hours < 1 || hours > 8760) {
      ui.postCacheHours.setAttribute('aria-invalid', 'true');
      ui.cacheSettingsStatus.textContent = 'Enter a whole number from 1 to 8760 hours.';
      ui.postCacheHours.focus();
      return;
    }
    ui.postCacheHours.removeAttribute('aria-invalid');
    const editAtStart = cacheSettingsEditSequence;
    cacheSettingsSequence++;
    ui.postCacheApply.disabled = true;
    ui.cacheSettingsStatus.textContent = 'Saving linked content lifetime…';
    try {
      const result = await invoke('set_cache_settings', { post_cache_hours: hours });
      applyCacheMembershipSnapshot(result);
      cacheSettingsDirty = cacheSettingsEditSequence !== editAtStart;
      ui.cacheSettingsStatus.textContent = `Saved · ${hours} hour${hours === 1 ? '' : 's'}.${cacheSettingsDirty ? ' The edited field has another unsaved value.' : ''}`;
      setStatus('Linked content lifetime updated', 'ready');
    } catch (error) {
      ui.cacheSettingsStatus.textContent = `Could not save the linked content lifetime. ${explainError(error)}`;
    } finally {
      ui.postCacheApply.disabled = false;
    }
  }

  async function selectThread(id, anchor = id, switchToReader = true, intent = 'normal') {
    if (unavailableThreadIds.has(id)) {
      if (preferences.postTabs.some((tab) => tab.id === id)) {
        activeId = id;
        articleVisit = null;
        preferences.activePostId = id;
        savePreferences();
        renderPostTabs();
      }
      setReaderMessage('This post is no longer cached. Fetch its subreddit again to read it.');
      if (switchToReader) setTab('reader');
      return;
    }
    const selected = threadCache.get(id) || readingFeed.find(thread => thread.id === id) ||
      [...listingBySubreddit.values()].flat().find((thread) => thread.id === id) ||
      (preferences.postTabs.some((tab) => tab.id === id) ? { id, title: id } : null);
    if (!selected) return;
    if (scrollView) viewScrollPositions.set(scrollView, window.scrollY);
    const transition = ++operationSequence;
    const startedAt = performance.now();
    pendingId = id;
    const tab = preferences.postTabs.find((item) => item.id === id);
    const cachedOnly = Boolean(intent === 'restore' && tab && tab.cachedOnly);
    const pendingDownload = cachedOnly ? getCachedThreadDownload(id) : getPostDownload(id);
    activeId = id;
    browseDraftOpen = false;
    loadedThreadIds.add(id);
    ensurePostTab(selected, anchor, { cachedOnly });
    beginArticleVisit(id, cachedOnly);
    pendingAnchor = anchor !== id ? anchor : null;
    if (switchToReader) setTab('reader');
    draw({ readerOnly: true });
    const openingAnchorGeneration = explicitAnchorGeneration;
    if (!ui.readerPanel.hidden) window.scrollTo(0, viewScrollPositions.get(`reader:${id}`) || 0);
    setFeedback('');
    setStatus('Opening post…');
    try {
      const download = await pendingDownload;
      if (transition !== operationSequence) return;
      if (browseDraftOpen) browseDraftOpen = false;
      const downloadedThread = download.thread;
      pendingId = null;
      activeId = id;
      // A newer comment choice owns the tab even while its discussion loads.
      const replayAnchor = explicitAnchorGeneration === openingAnchorGeneration;
      pendingAnchor = replayAnchor && anchor !== id ? anchor : null;
      ensurePostTab(downloadedThread, replayAnchor ? anchor || id : null, { cachedOnly });
      const renderStartedAt = performance.now();
      const readerScroll = window.scrollY;
      draw({ readerOnly: true });
      if (!ui.readerPanel.hidden) window.scrollTo(0, readerScroll);
      recordClientEvent('reader_render', performance.now() - renderStartedAt, downloadedThread.comments.length + download.media.length);
      if (replayAnchor) void focusAnchor(id, anchor, null);
      setFeedback('');
      const elapsed = performance.now() - startedAt;
      recordClientEvent('post_fetch', elapsed, downloadedThread.comments.length + download.media.length);
      setStatus('Ready', 'ready');
      if (!cachedOnly && !ui.readerPanel.hidden && mediaHintsByThread.has(id) && !(mediaByThread.get(id) || []).length) void loadReaderMedia(id);
    } catch (error) {
      if (transition !== operationSequence) return;
      recordClientEvent('post_fetch', performance.now() - startedAt, 0);
      pendingId = null;
      updateFeedSelection();
      if (!currentThread()) setReaderMessage('This post could not be loaded.', true);
      setFeedback(`Could not load the discussion. ${explainError(error)}`, true, () => void selectThread(id, anchor, true, cachedOnly ? 'restore' : 'normal'));
      setStatus('Discussion unavailable', 'error');
    } finally {
      stopOperationProgress(transition);
    }
    const thread = currentThread();
  }

  function currentDownloadIfSuperseded(result, id, requestOwners) {
    if (ownerGeneration(id) === requestOwners) return null;
    const thread = threadCache.get(id);
    if (!thread || !loadedThreadIds.has(id) || thread.comments_status === 'not_loaded') return null;
    validateThreadDownload(result, id, { allowNotLoaded: true });
    return { cached: true, thread, media: mediaByThread.get(id) || [] };
  }

  function getPostDownload(id) {
    let pending = postLoadsInFlight.get(id);
    if (!pending) {
      const requestOwners = ownerGeneration(id);
      pending = invoke('fetch_thread', { id, include_media: false }).then((result) => {
        const current = currentDownloadIfSuperseded(result, id, requestOwners);
        if (current) return current;
        const thread = acceptThreadDownload(result, id, requestOwners, { allowNotLoaded: true });
        if (!result.cache?.comments_hit) lastChecked.set('comment:' + id, Date.now());
        if (result.media.length || !mediaByThread.has(id)) mediaByThread.set(id, result.media);
        return { cached: result.cache?.comments_hit === true, thread, media: result.media };
      }).finally(() => postLoadsInFlight.delete(id));
      postLoadsInFlight.set(id, pending);
    }
    return pending;
  }

  function hasCachedPostTab(id) {
    return preferences.postTabs.some((tab) => tab.id === id && tab.cachedOnly);
  }

  function openPostInBackground(thread) {
    if (hasCachedPostTab(thread.id)) return;
    ensurePostTab(thread, thread.id, { activate: false });
    void getPostDownload(thread.id).then(() => renderPostTabs()).catch((error) => toast(`Could not load background post. ${explainError(error)}`));
  }

  function readCachedThreadDownload(id) {
    let pending = cachedThreadOpensInFlight.get(id);
    if (!pending) {
      const requestOwners = ownerGeneration(id);
      pending = invoke('open_cached_thread', { id })
        .then((result) => ({ result, requestOwners }))
        .finally(() => cachedThreadOpensInFlight.delete(id));
      cachedThreadOpensInFlight.set(id, pending);
    }
    return pending;
  }

  function acceptCachedThreadFlight(id, flight) {
    if (flight.accepted) return flight.accepted;
    const { result, requestOwners } = flight;
    const current = currentDownloadIfSuperseded(result, id, requestOwners);
    if (current) return (flight.accepted = current);
    const thread = acceptThreadDownload(result, id, requestOwners, { allowNotLoaded: true, updateListings: false, fetchPreviews: false });
    const media = result.media;
    mediaByThread.set(id, media);
    return (flight.accepted = { cached: true, thread, media });
  }

  async function getCachedThreadDownload(id) {
    return acceptCachedThreadFlight(id, await readCachedThreadDownload(id));
  }

  function expandCommentAncestors(thread, anchor) {
    if (!collapsedCommentIds.size || anchor === thread.id) return;
    const parents = new Map((thread.comments || []).map((comment) => [comment.id, comment.parent_id]));
    const seen = new Set([anchor]);
    for (let id = parents.get(anchor); id && id !== thread.id && !seen.has(id); id = parents.get(id)) {
      seen.add(id);
      collapsedCommentIds.delete(`${thread.id}:${id}`);
    }
  }

  async function openCachedSearchHit(hit) {
    const id = hit && hit.id;
    if (typeof id !== 'string' || !/^t3_[A-Za-z0-9_]+$/.test(id)) return;
    const anchor = typeof hit.comment_id === 'string' && /^t1_[A-Za-z0-9_]+$/.test(hit.comment_id) ? hit.comment_id : id;
    cancelCacheSearch({ hide: true });
    const transition = ++operationSequence;
    const startedAt = performance.now();
    setCacheSearchPanel(false);
    setTab('reader');
    setReaderMessage('Opening cached post…');
    setFeedback('Opening the cached copy…');
    setStatus('Opening cached post…');
    startOperationProgress('Opening cached post', transition);
    try {
      const download = await getCachedThreadDownload(id);
      if (transition !== operationSequence) return;
      const thread = download.thread;
      const media = download.media;
      activeId = id;
      pendingAnchor = anchor;
      ensurePostTab(thread, anchor, { cachedOnly: true });
      beginArticleVisit(id, true);
      draw();
      void focusAnchor(id, anchor, null);
      setFeedback('');
      recordClientEvent('cache_search_open', performance.now() - startedAt, media.length);
      setStatus('Opened cached post · no source fetch', 'ready');
    } catch (error) {
      if (transition !== operationSequence) return;
      setReaderMessage(`Could not open this downloaded post. ${explainError(error)}`, true);
      setFeedback(`Could not open this cached result. No source fetch was attempted. ${explainError(error)}`, true, () => void openCachedSearchHit(hit));
      setStatus('Cached post unavailable', 'error');
    } finally {
      stopOperationProgress(transition);
    }
  }

  async function refreshLocal() {
    const transition = ++operationSequence;
    pendingId = null;
    renderList();
    const selectedId = activeId;
    const anchor = snapshot && snapshot.position && snapshot.position[0] === selectedId ? snapshot.position[1] : selectedId;
    try {
      const result = await invoke('snapshot');
      if (transition !== operationSequence) return;
      await receiveSnapshot(result, selectedId, selectedId ? anchor : null);
      setStatus(`${result.threads.length} local posts`, 'ready');
      setFeedback('');
    } catch (error) {
      if (transition !== operationSequence) return;
      setFeedback(`Could not refresh the local library. Current reader content is unchanged. ${explainError(error)}`, true, () => void refreshLocal());
      setStatus('Local refresh failed', 'error');
    }
  }

  async function runImport(command, args, preferredId = null) {
    const transition = ++operationSequence;
    pendingId = null;
    renderList();
    try {
      const result = await invoke(command, args);
      if (transition !== operationSequence) return;
      rememberSnapshotThreads(result);
      mergeImportedListings(result.threads);
      await receiveSnapshot(result);
      mediaByThread.clear();
      await loadLibraryState({ quiet: true });
      const first = preferredId || (result.threads[0] && result.threads[0].id);
      setStatus('Import complete · choose a post to load its thread', 'ready');
      setFeedback('');
      toast('Snapshot imported into the local library.');
      if (first) {
        const button = ui.list.querySelector(`[data-thread-id="${CSS.escape(first)}"]`);
        if (button) button.querySelector('.thread-open')?.focus();
      }
    } catch (error) {
      if (transition !== operationSequence) return;
      setStatus('Import failed', 'error');
      setFeedback(`Import failed. Existing reader content is unchanged. ${explainError(error)}`, true);
    }
  }

  async function pruneAll() {
    if (!window.confirm('Remove unprotected cached posts? Saved Keep forever items and protected groups remain. This prunes cached post text only; downloaded media is not deleted.')) return;
    ui.clear.disabled = true;
    const transition = ++operationSequence;
    pendingId = null;
    renderList();
    try {
      const result = await invoke('prune_cache', { before: 253402300800 });
      if (transition !== operationSequence) return;
      if (!result || !Array.isArray(result.threads)) throw new Error('Native prune returned an invalid Snapshot.');
      const available = new Set(result.threads.map((thread) => thread.id));
      for (const id of [...threadCache.keys()]) {
        if (available.has(id)) continue;
        threadCache.delete(id);
        loadedThreadIds.delete(id);
        mediaByThread.delete(id);
        mediaHintsByThread.delete(id);
        inlineExpanded.delete(id);
        unavailableThreadIds.add(id);
      }
      for (const id of [...mediaHintsByThread.keys()]) if (!available.has(id)) mediaHintsByThread.delete(id);
      for (const [subreddit, listing] of listingBySubreddit) {
        listingBySubreddit.set(subreddit, listing.filter((thread) => available.has(thread.id)));
      }
      for (const subreddit of Object.keys(preferences.listings)) {
        preferences.listings[subreddit] = preferences.listings[subreddit].filter((id) => available.has(id));
      }
      for (const tab of preferences.postTabs) {
        if (available.has(tab.id)) unavailableThreadIds.delete(tab.id);
        else unavailableThreadIds.delete(tab.id);
      }
      const selectedId = activeId && available.has(activeId) ? activeId : null;
      const selectedAnchor = selectedId ? pendingAnchor : null;
      if (!selectedId) activeId = null;
      preferences.postTabs = preferences.postTabs.filter((tab) => available.has(tab.id));
      if (preferences.activePostId && !available.has(preferences.activePostId)) preferences.activePostId = null;
      savePreferences();
      await receiveSnapshot(result, selectedId, selectedAnchor);
      await loadLibraryState({ quiet: true });
      setStatus('Unprotected post cache pruned · protected items remain', 'ready');
      setFeedback('Unprotected cached post text was pruned. Saved Keep forever items and protected groups remain; downloaded media was not deleted.');
      toast('Unprotected cached posts pruned.');
    } catch (error) {
      if (transition !== operationSequence) return;
      setStatus(`Cache clear failed`, 'error');
      setFeedback(`Could not clear the local cache. ${explainError(error)}`, true, () => void pruneAll());
    } finally {
      ui.clear.disabled = false;
    }
  }

  function validateAppLink(link) {
    if (!link || !['post', 'subreddit'].includes(link.kind) || typeof link.url !== 'string') return null;
    if (!/^[a-z0-9_]{2,21}$/i.test(link.subreddit || '') || !['hot', 'new', 'top', 'rising'].includes(link.sort) || !['hour', 'day', 'week', 'month', 'year', 'all'].includes(link.top_period)) return null;
    let url;
    try { url = new URL(link.url); } catch (_) { return null; }
    if (url.protocol !== 'https:' || url.hostname !== 'www.reddit.com' || url.port || url.username || url.password || url.hash) return null;
    const pathSubreddit = url.pathname.match(/^\/r\/([a-z0-9_]{2,21})(?:\/(.*))?$/i);
    if (!pathSubreddit || pathSubreddit[1].toLowerCase() !== link.subreddit.toLowerCase()) return null;
    if (link.kind === 'subreddit') {
      if (link.id !== null || link.anchor !== null) return null;
      const suffix = pathSubreddit[2] || '';
      if (suffix.toLowerCase() !== `${link.sort}/`) return null;
      const expectedSearch = link.sort === 'top' ? `?t=${link.top_period}` : '';
      if (url.search !== expectedSearch) return null;
    } else {
      if (url.search) return null;
      const postPath = (pathSubreddit[2] || '').match(/^comments\/([A-Za-z0-9]+)(?:\/|$)/i);
      if (!postPath || typeof link.id !== 'string' || !/^t3_[A-Za-z0-9_]+$/.test(link.id) || postPath[1].toLowerCase() !== link.id.slice(3).toLowerCase()) return null;
      if (link.anchor !== null && (typeof link.anchor !== 'string' || !/^t1_[A-Za-z0-9_]+$/.test(link.anchor))) return null;
    }
    return { ...link, subreddit: link.subreddit.toLowerCase() };
  }

  function closeRoutingDialogs() {
    for (const dialog of [ui.settingsDialog, ui.diagnosticsDialog, $('#offline-dialog')]) {
      if (!dialog.open) continue;
      if (typeof dialog.close === 'function') dialog.close();
      else dialog.removeAttribute('open');
    }
    setCacheSearchPanel(false);
  }

  async function handleAppLink(rawLink) {
    const link = validateAppLink(rawLink);
    if (!link) {
      setFeedback('Ignored an invalid app link.');
      return;
    }
    closeRoutingDialogs();
    if (link.kind === 'subreddit') {
      preferences.postSort = link.sort;
      preferences.topPeriod = link.top_period;
      savePreferences();
      setTab('browse');
      await browseSubreddit(`/r/${link.subreddit}`);
      return;
    }

    const transition = ++operationSequence;
    setTab('reader');
    setFeedback('Opening shared post…');
    setStatus('Opening shared post…');
    startOperationProgress('Opening shared post', transition);
    try {
      const requestOwners = ownerGeneration(link.id);
      const result = await invoke('open_link_post', { url: link.url });
      if (transition !== operationSequence) return;
      const current = currentDownloadIfSuperseded(result, link.id, requestOwners);
      const thread = current ? current.thread : acceptThreadDownload(result, link.id, requestOwners);
      const media = current ? current.media : result.media;
      if (!current) mediaByThread.set(link.id, media);
      const readerVisible = !ui.readerPanel.hidden;
      const readerScroll = scrollView === `reader:${link.id}` ? window.scrollY : viewScrollPositions.get(`reader:${link.id}`) || 0;
      activeId = link.id;
      pendingId = null;
      if (readerVisible) setTab('reader');
      const anchor = link.anchor && findComment(thread, link.anchor) ? link.anchor : link.id;
      pendingAnchor = anchor;
      ensurePostTab(thread, anchor);
      expandCommentAncestors(thread, anchor);
      beginArticleVisit(link.id, false);
      void focusAnchor(link.id, anchor, null);
      draw({ sharedAnchor: readerVisible });
      if (readerVisible) window.scrollTo(0, readerScroll);
      setFeedback('');
      setStatus(`Opened shared post · ${media.length} local media item${media.length === 1 ? '' : 's'}`, 'ready');
    } catch (error) {
      if (transition !== operationSequence) return;
      setFeedback(`Could not open the shared post. ${explainError(error)}`, true);
      setStatus('Shared post could not be opened', 'error');
    } finally {
      stopOperationProgress(transition);
    }
  }

  function requestAppLinkDrain() {
    appLinkDrainRequested = true;
    if (appLinksReady) void drainAppLinks();
  }

  async function drainAppLinks() {
    if (!invoke || !appLinksReady || appLinkDrainBusy || !appLinkDrainRequested) return;
    appLinkDrainBusy = true;
    try {
      while (appLinkDrainRequested) {
        appLinkDrainRequested = false;
        const links = await invoke('take_app_links');
        if (!Array.isArray(links)) throw new Error('Native app-link queue returned an invalid result.');
        for (const link of links) await handleAppLink(link);
      }
    } catch (error) {
      setFeedback(`Could not read queued app links. ${explainError(error)}`, true);
      setStatus('App link queue unavailable', 'error');
    } finally {
      appLinkDrainBusy = false;
      if (appLinkDrainRequested) queueMicrotask(() => void drainAppLinks());
    }
  }

  function listenForAppLinks() {
    const eventApi = tauri && tauri.event;
    if (!eventApi || typeof eventApi.listen !== 'function') return;
    try {
      Promise.resolve(eventApi.listen('hrungnir-app-links', () => requestAppLinkDrain()))
        .then(() => requestAppLinkDrain())
        .catch((error) => {
          setFeedback(`Could not listen for app links. ${explainError(error)}`, true);
          setStatus('App links unavailable', 'error');
        });
    } catch (error) {
      setFeedback(`Could not listen for app links. ${explainError(error)}`, true);
      setStatus('App links unavailable', 'error');
    }
  }

  function handleCloseActivePostTab() {
    if (browseDraftOpen) closeBrowseDraftTab();
    else if (activeId) closePostTab(activeId);
  }

  function listingKeyboardItems() {
    return [...ui.list.querySelectorAll('.thread-open, .cache-search-hit')].filter((item) => item.getClientRects().length);
  }

  function focusKeyboardItem(item) {
    if (!item || !item.getClientRects().length) return;
    item.focus({ preventScroll: true });
    const visible = item.matches('.comment') ? item.querySelector(':scope > .comment-card') : item;
    (visible || item).scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  function restoreListingFocus(id) {
    if (!id || ui.browsePanel.hidden) return;
    const item = listingKeyboardItems().find((item) => item.closest('[data-thread-id]')?.dataset.threadId === id);
    item?.focus({ preventScroll: true });
  }

  function focusFirstListing() {
    const item = listingKeyboardItems()[0];
    if (item) focusKeyboardItem(item);
    else { ui.currentSubreddit.tabIndex = -1; focusKeyboardItem(ui.currentSubreddit); }
  }

  function returnToPostList() {
    cancelRedditSearch({ clearFeedback: true });
    stopOperationProgress(operationSequence);
    operationSequence++;
    pendingId = null;
    setTab('browse');
    updateFeedSelection();
    setFeedback('');
    const selected = activeId && ui.list.querySelector('[data-thread-id="' + CSS.escape(activeId) + '"]');
    focusKeyboardItem(selected?.querySelector('.thread-open') || (selected?.matches('.cache-search-hit') ? selected : null) ||
      ui.list.querySelector('.thread-open, .cache-search-hit'));
  }

  function moveKeyboardFocus(items, current, direction) {
    if (!items.length) return;
    const index = items.indexOf(current);
    focusKeyboardItem(items[index < 0 ? 0 : Math.max(0, Math.min(items.length - 1, index + direction))]);
  }

  async function openKeyboardCommunity(button) {
    const sequence = keyboardNavigationSequence;
    const name = button.dataset.subreddit;
    await browseSubreddit(`/r/${name}`);
    if (sequence === keyboardNavigationSequence && !ui.browsePanel.hidden && activeSubreddit === name) focusFirstListing();
  }

  async function openKeyboardPost(button) {
    const sequence = keyboardNavigationSequence;
    if (button.matches('.web-search-hit')) {
      const hit = redditSearch?.hits?.find(row => row.id === button.dataset.threadId);
      if (hit?.link) await handleAppLink(hit.link);
    } else if (button.matches('.cache-search-hit')) {
      if (!button.dataset.threadId) { button.click(); return; }
      await openCachedSearchHit({ id: button.dataset.threadId, comment_id: button.dataset.commentId || null });
    } else button.click();
    if (sequence === keyboardNavigationSequence && !ui.readerPanel.hidden) {
      const anchor = button.dataset.commentId;
      const comment = anchor ? [...ui.view.querySelectorAll('.comment')].find((item) => item.dataset.commentId === anchor) : null;
      focusKeyboardItem(comment || ui.view);
    }
  }

  // Follow the rendered tree, skipping folded branches without measuring
  // the layout of every comment on every keystroke.
  function adjacentComment(current, forward) {
    if (!current) return ui.view.querySelector('.comment-list > .comment');
    const children = node => node.querySelector(':scope > .children:not([hidden])');
    if (forward) {
      const first = children(current)?.firstElementChild;
      if (first) return first;
      for (let node = current; node; node = node.parentElement.closest('.comment')) {
        if (node.nextElementSibling) return node.nextElementSibling;
      }
      return current;
    }
    let node = current.previousElementSibling;
    if (!node) return current.parentElement.closest('.comment') || current;
    for (let last; (last = children(node)?.lastElementChild);) node = last;
    return node;
  }

  function handleReaderKeyboard(event, key, target) {
    const comment = target?.closest('.comment');
    if (key === 'j' || key === 'k') {
      const next = adjacentComment(comment, key === 'j');
      if (next) focusKeyboardItem(next);
      else window.scrollBy(0, key === 'j' ? 80 : -80);
    } else if (key === 'h' || key === 'Escape') {
      if (key === 'Escape' || !comment) { returnToPostList(); return; }
      const collapse = comment.querySelector(':scope > .comment-card .comment-actions button[aria-expanded]');
      if (collapse && !collapse.disabled && collapse.getAttribute('aria-expanded') === 'true') { collapse.click(); focusKeyboardItem(comment); }
      else focusKeyboardItem(comment.parentElement.closest('.comment') || ui.view);
    } else if (key === 'l') {
      const link = target?.closest('a');
      if (link) { link.click(); return; }
      if (!comment) { focusKeyboardItem(adjacentComment(null, true)); return; }
      const collapse = comment.querySelector(':scope > .comment-card .comment-actions button[aria-expanded]');
      if (collapse?.getAttribute('aria-expanded') === 'false') collapse.click();
      else focusKeyboardItem(comment.querySelector(':scope > .children > .comment'));
    }
  }

  function focusSearch() {
    if (document.body.classList.contains('focus-reading')) setReadingFocus(false);
    for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
    ui.cacheSearch.focus();
    ui.cacheSearch.select();
    ui.cacheSearch.scrollIntoView({ block: 'nearest' });
  }

  function switchNavigationTab(target, direction) {
    if (target?.closest('#subreddit-list')) {
      const tabs = [...ui.subreddits.querySelectorAll('.subreddit-visit')];
      const index = tabs.indexOf(target.closest('.subreddit-visit'));
      const next = tabs[(Math.max(0, index) + direction + tabs.length) % tabs.length];
      if (!next) return;
      const name = next.dataset.subreddit;
      const navigation = keyboardNavigationSequence;
      void browseSubreddit(`/r/${name}`).then(() => {
        if (navigation === keyboardNavigationSequence) focusKeyboardItem([...ui.subreddits.querySelectorAll('.subreddit-visit')].find((item) => item.dataset.subreddit === name));
      });
      return;
    }
    const tabs = [...document.querySelectorAll('.reader-tabs [role="tab"]')].filter((tab) => !tab.hidden);
    let index = tabs.indexOf(target?.closest('[role="tab"]'));
    if (index < 0) index = tabs.findIndex((tab) => tab.getAttribute('aria-selected') === 'true');
    const next = tabs[(Math.max(0, index) + direction + tabs.length) % tabs.length];
    next?.click();
    // Rendering recreates post-tab buttons; focus the replacement.
    focusKeyboardItem([...document.querySelectorAll('.reader-tabs [role="tab"]')].find((tab) => tab.getAttribute('aria-label') === next?.getAttribute('aria-label') && tab.id === next?.id));
  }

  function renderSearchCommunities(appendOnly = false) {
    const container = $('#search-communities');
    if (!appendOnly) container.replaceChildren();
    const names = [...new Set((redditSearch?.threads || []).map((thread) => thread.subreddit))];
    container.hidden = !names.length;
    if (!names.length) return;
    if (!container.firstChild) container.append(element('span', 'small muted', 'Search within:'));
    const rendered = new Set([...container.querySelectorAll('button')].map((button) => button.dataset.subreddit));
    for (const name of names.slice(0, 12)) {
      if (rendered.has(name)) continue;
      const button = element('button', 'button secondary', `r/${name}`);
      button.dataset.subreddit = name;
      button.type = 'button';
      button.addEventListener('click', () => {
        activeSubreddit = name;
        ui.input.value = `/r/${name}`;
        $('#search-scope').value = redditSearch?.feed ? 'feed' : 'subreddit';
        $('#search-smart').disabled = Boolean(redditSearch?.feed);
        void submitHeaderSearch();
      });
      container.append(button);
    }
  }

  function handleNavigationKeyboard(event) {
    if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || document.querySelector('dialog[open]')) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"]), video, audio')) return;
    const key = ({ ArrowLeft: 'h', ArrowDown: 'j', ArrowUp: 'k', ArrowRight: 'l' })[event.key] || (event.key.length === 1 ? event.key.toLowerCase() : event.key);
    if (event.shiftKey && ['h', 'j', 'k', 'l'].includes(key)) {
      event.preventDefault();
      switchNavigationTab(target, key === 'h' || key === 'k' ? -1 : 1);
      return;
    }
    if (key === 'Escape' && document.body.classList.contains('focus-reading')) {
      event.preventDefault();
      setReadingFocus(false);
      return;
    }
    if (key === '/') { event.preventDefault(); focusSearch(); return; }
    if (key === '?') { event.preventDefault(); closeHeaderTools(); $('#keyboard-help-dialog').showModal(); return; }
    if (!ui.readerPanel.hidden && (key === '[' || key === ']')) {
      event.preventDefault();
      if (!event.repeat) stepPost(key === '[' ? -1 : 1);
      return;
    }
    if (target?.closest('#reading-index') && key !== 'Escape') return;
    if (!['h', 'j', 'k', 'l', 'Escape', 'Enter'].includes(key)) return;
    if (event.repeat && (key === 'l' || key === 'Enter')) { event.preventDefault(); return; }
    const community = target?.closest('.subreddit-visit');
    const listingItem = target?.closest('.thread-open, .cache-search-hit');
    const dropdown = listingItem && ui.cacheSearchResults.contains(listingItem);
    if (key === 'Enter' && !community && !listingItem) return;
    if (ui.list.inert && !dropdown && !ui.browsePanel.hidden) return;
    keyboardNavigationSequence++;
    if (dropdown) {
      event.preventDefault();
      if (key === 'j' || key === 'k') moveKeyboardFocus([...ui.cacheSearchResults.querySelectorAll('.cache-search-hit')], listingItem, key === 'j' ? 1 : -1);
      else if (key === 'h' || key === 'Escape') { cancelCacheSearch({ hide: true }); ui.cacheSearch.focus(); }
      else if (key === 'l' || key === 'Enter') void openKeyboardPost(listingItem);
      return;
    }
    if (community) {
      event.preventDefault();
      if (key === 'j' || key === 'k') moveKeyboardFocus([...ui.subreddits.querySelectorAll('.subreddit-visit')], community, key === 'j' ? 1 : -1);
      else if (key === 'l' || key === 'Enter') void openKeyboardCommunity(community);
      return;
    }
    if (!ui.readerPanel.hidden) {
      if (key === 'Enter') return;
      event.preventDefault();
      handleReaderKeyboard(event, key, target);
      return;
    }
    if (ui.browsePanel.hidden) return;
    event.preventDefault();
    if (key === 'h') {
      const communities = [...ui.subreddits.querySelectorAll('.subreddit-visit')];
      focusKeyboardItem(communities.find((item) => item.dataset.subreddit === activeSubreddit) || communities[0]);
    } else if (key === 'j' || key === 'k') moveKeyboardFocus(listingKeyboardItems(), listingItem, key === 'j' ? 1 : -1);
    else if ((key === 'l' || key === 'Enter') && listingItem) void openKeyboardPost(listingItem);
  }

  async function submitHeaderSearch() {
    const query = ui.cacheSearch.value.trim();
    const navigation = keyboardNavigationSequence;
    const previousResults = redditSearch;
    cancelCacheSearch({ hide: true });
    const community = communityShortcut(query);
    if (community) {
      document.querySelector('.search-options').open = false;
      await browseSubreddit('/r/' + community);
      if (navigation === keyboardNavigationSequence && !redditSearch && activeSubreddit === community &&
          !ui.browsePanel.hidden && !ui.cacheSearch.value) focusFirstListing();
      return;
    }
    await searchReddit(query, 'relevance', 'all');
    // A failed retry keeps the previous results. Focusing them would scroll
    // the recovery buttons behind the sticky controls.
    if (redditSearch !== previousResults && !ui.browsePanel.hidden &&
        redditSearch?.query === query && navigation === keyboardNavigationSequence) {
      document.querySelector('.search-options').open = false;
      focusFirstListing();
    }
  }

  function listenForTabShortcuts() {
    const eventApi = tauri && tauri.event;
    if (!eventApi || typeof eventApi.listen !== 'function') return;
    Promise.resolve(eventApi.listen('tab-shortcut', (event) => {
      const action = event && event.payload;
      if (action === 'focus-search') focusSearch();
      if (action === 'settings') openSettings();
      if (action === 'check-updates') { openSettings(); void checkForUpdates(); }
      if (action === 'new' || action === 'close') dispatchTabShortcut(action, 'native');
    })).catch((error) => {
      console.warn('Could not listen for native tab shortcuts.', error);
    });
  }

  let updateBusy = false;
  let updateInstalled = false;

  function openSettings() {
    closeHeaderTools();
    if ($('#keyboard-help-dialog').open) $('#keyboard-help-dialog').close();
    if (ui.diagnosticsDialog.open) ui.diagnosticsDialog.close();
    if (!ui.settingsDialog.open) {
      if (typeof ui.settingsDialog.showModal === 'function') ui.settingsDialog.showModal();
      else ui.settingsDialog.setAttribute('open', '');
    }
    void loadPostCacheSettings();
    void loadLibraryState({ quiet: true });
  }

  function closeHeaderTools() {
    const disclosure = $('.header-tools');
    if (disclosure) disclosure.open = false;
  }

  function focusHeaderTools(event) {
    const dialog = event?.currentTarget;
    const active = document.activeElement;
    const disclosure = $('.header-tools');
    const focusReturnedToClosedOpener = disclosure && !disclosure.open && disclosure.contains(active);
    if (active !== document.body && !focusReturnedToClosedOpener && !(dialog && (dialog === active || dialog.contains(active)))) return;
    disclosure?.querySelector(':scope > summary')?.focus();
  }

  async function checkForUpdates(quiet = false) {
    if (updateBusy || updateInstalled || !invoke) return;
    updateBusy = true;
    $('#check-updates').disabled = true;
    $('#install-update').hidden = true;
    $('#update-notes').hidden = true;
    $('#update-status').textContent = 'Checking for updates…';
    try {
      const result = await invoke('check_for_updates');
      if (!result || typeof result.current_version !== 'string') throw new Error('Invalid update response.');
      $('#app-version').textContent = `Hrungnir ${result.current_version}`;
      if (result.available) {
        $('#update-status').textContent = `Hrungnir ${result.available.version} is available. Install it, then restart when you are ready.`;
        $('#update-notes').textContent = result.available.notes || '';
        $('#update-notes').hidden = !result.available.notes;
        $('#install-update').hidden = false;
        if (quiet) toast(`Hrungnir ${result.available.version} is available. Open Settings to update.`);
      } else $('#update-status').textContent = 'You’re up to date.';
    } catch (error) {
      $('#update-status').textContent = `Could not check for updates. ${explainError(error)} Try again when you are connected.`;
    } finally {
      updateBusy = false;
      $('#check-updates').disabled = false;
    }
  }

  async function installAppUpdate() {
    if (updateBusy || updateInstalled || !invoke) return;
    updateBusy = true;
    $('#check-updates').disabled = true;
    $('#install-update').disabled = true;
    $('#update-status').textContent = 'Downloading and verifying update…';
    try {
      await invoke('install_update');
      updateInstalled = true;
      $('#install-update').hidden = true;
      $('#restart-update').hidden = false;
      $('#update-status').textContent = 'Update installed. Restart when you are ready to finish.';
    } catch (error) {
      $('#update-status').textContent = `Could not install the update. ${explainError(error)} Your current app is still running; you can retry.`;
    } finally {
      updateBusy = false;
      $('#check-updates').disabled = updateInstalled;
      $('#install-update').disabled = false;
    }
  }

  function configure() {
    setupReadingControls();
    if ('IntersectionObserver' in window) {
      listingSentinelObserver = new IntersectionObserver((entries) => {
        if (entries.some((entry) => entry.isIntersecting)) void loadNextListingPage();
      }, { root: null, rootMargin: '240px 0px', threshold: 0 });
    }
    ui.listingLoadMore.addEventListener('click', () => {
      if (redditSearch && !redditSearch.cached) { void loadMoreSearchResults(); return; }
      if (redditSearch || ui.browsePanel.hidden || ui.browse.disabled || listingPageInFlight.has(activeSubreddit)) return;
      const state = listingPaginationBySubreddit.get(activeSubreddit);
      if (isExpiredListingCursor(state?.error)) void browseSubreddit(`/r/${activeSubreddit}`, state.spec);
      else void loadNextListingPage();
    });
    document.addEventListener('keydown', (event) => {
      if (!(event.repeat && (event.key === 'l' || event.key === 'Enter'))) keyboardNavigationSequence++;
    }, { capture: true });
    document.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape' || document.querySelector('dialog[open]')) return;
      const options = document.querySelector('.search-options[open]');
      const tools = document.querySelector('.header-tools[open]');
      const disclosure = options || tools;
      if (!disclosure) return;
      disclosure.open = false;
      disclosure.querySelector('summary')?.focus();
      event.preventDefault();
      event.stopPropagation();
    });
    window.addEventListener('pagehide', releaseAllMediaWatches);
    window.addEventListener('keydown', (event) => {
      if (!(event.metaKey || event.ctrlKey) || event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === 'r' && !event.shiftKey && (!ui.readerPanel.hidden || !ui.browsePanel.hidden)) {
        event.preventDefault();
        if (!event.repeat) checkOpenView(true);
        return;
      }
      if (key === 'l') {
        event.preventDefault();
        event.stopPropagation();
        focusSearch();
        return;
      }
      if (key === ',') {
        event.preventDefault();
        event.stopPropagation();
        openSettings();
        return;
      }
      if (key !== 't' && key !== 'w') return;
      event.preventDefault();
      event.stopPropagation();
      if (key === 't') dispatchTabShortcut('new', 'keyboard');
      else dispatchTabShortcut('close', 'keyboard');
    });
    ui.fetchAllMedia.addEventListener('click', () => void fetchAllListedMedia());
    autoMedia.addEventListener('change', changeAutomaticMedia);
    autoMediaScope.addEventListener('change', () => {
      if (autoMedia.checked) changeAutomaticMedia();
      else updateFetchAllMediaControl();
    });
    ui.newBrowseTab.addEventListener('click', openBrowseDraftTab);
    ui.publicHome.addEventListener('click', () => void browseSubreddit('/r/popular', { publicHome: true }));
    $('.reader-tabs').addEventListener('keydown', (event) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const key = event.key.toLowerCase();
      if (!['h', 'j', 'k', 'l', 'arrowleft', 'arrowright', 'arrowup', 'arrowdown'].includes(key)) return;
      event.preventDefault();
      event.stopPropagation();
      switchNavigationTab(event.target, ['h', 'k', 'arrowleft', 'arrowup'].includes(key) ? -1 : 1);
    }, true);
    for (const [id, preference] of [['post-tabs-layout', 'postTabsLayout'], ['subreddit-tabs-layout', 'subredditTabsLayout']]) {
      $(`#${id}`).addEventListener('change', (event) => {
        preferences[preference] = event.target.value;
        savePreferences();
        applyAppearance();
      });
    }
    ui.theme.addEventListener('change', () => {
      preferences.theme = ['system', 'classified', 'classified_light'].includes(ui.theme.value) ? ui.theme.value : 'system';
      applyAppearance();
      savePreferences();
    });
    ui.accent.addEventListener('change', () => {
      preferences.accent = ['blue', 'red', 'amber', 'teal'].includes(ui.accent.value) ? ui.accent.value : 'blue';
      applyAppearance();
      savePreferences();
    });
    ui.tabs.forEach((button) => button.addEventListener('click', () => setTab(button.dataset.tab)));
    ui.tabs.filter((button) => button.getAttribute('role') === 'tab').forEach((button) => button.addEventListener('keydown', (event) => {
      const tabs = [...document.querySelectorAll('.reader-tabs [role="tab"]')].filter((tab) => !tab.hidden);
      const index = tabs.indexOf(button);
      const next = event.key === 'ArrowRight' ? (index + 1) % tabs.length
        : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length
          : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
      if (next < 0) return;
      event.preventDefault();
      tabs[next].focus();
      tabs[next].scrollIntoView({ block: 'nearest', inline: 'nearest' });
      tabs[next].click();
    }));
    bindReaderOptions();
    bindRefresh();
    bindOffline();
    ui.settingsOpen.addEventListener('click', openSettings);
    $('#check-updates').addEventListener('click', () => void checkForUpdates());
    $('#install-update').addEventListener('click', () => void installAppUpdate());
    $('#restart-update').addEventListener('click', async () => {
      try { await invoke('restart_updated_app'); }
      catch (error) { $('#update-status').textContent = `Could not restart. ${explainError(error)} Quit and reopen Hrungnir to finish.`; }
    });
    if (tauri?.event?.listen) {
      void Promise.resolve(tauri.event.listen('update-progress', (event) => {
        if (!updateBusy || $('#install-update').hidden) return;
        const { downloaded, total } = event.payload || {};
        $('#update-status').textContent = total > 0
          ? `Downloading update… ${Math.min(100, Math.round(downloaded * 100 / total))}%`
          : 'Downloading update…';
      })).catch(() => {});
    }
    if (invoke) {
      void invoke('app_update_version').then((version) => { if (version) $('#app-version').textContent = `Hrungnir ${version}`; }).catch(() => {});
      void checkForUpdates(true);
    } else $('#check-updates').disabled = true;
    ui.settingsClose.addEventListener('click', () => {
      if (typeof ui.settingsDialog.close === 'function') ui.settingsDialog.close();
      else ui.settingsDialog.removeAttribute('open');
      focusHeaderTools();
    });
    ui.settingsDialog.addEventListener('click', (event) => {
      if (event.target === ui.settingsDialog && typeof ui.settingsDialog.close === 'function') ui.settingsDialog.close();
    });
    ui.settingsDialog.addEventListener('close', focusHeaderTools);
    const nativeControls = [ui.publicHome, ui.input, ui.browse, ui.browseRefresh, ui.fetchAllMedia, ui.postSort, ui.topPeriod, ui.demo, ui.fileButton, ui.file, ui.clear, ui.diagnosticsRefresh, ui.supportExport, ui.cacheSearch, ui.cacheSearchSubmit, ui.cacheSearchClear, ui.postCacheHours, ui.postCacheApply, ui.subredditGroupFilter, ui.librarySearch, ui.libraryCollectionFilter, ui.libraryKindFilter, ui.libraryExport, ui.libraryImport, ui.saveLinkUrl, ui.saveLinkKind, ui.saveLinkCollection, ui.saveLinkForever, ui.saveLinkButton, ui.groupSelect, ui.groupName, ui.groupSubreddits, ui.groupPostHours, ui.groupPostForever, ui.groupMediaHours, ui.groupMediaForever, ui.groupSave, ui.groupDelete];
    if (!invoke) {
      setStatus('Native app required', 'error');
      setReaderMessage('Launch this reader in the Tauri app to fetch posts, comments, and local media. The standalone page has no network or mock fallback.', true);
      for (const control of nativeControls) control.disabled = true;
      setFeedback('Native operations are unavailable outside the app.', true);
      return;
    }
    updateFetchAllMediaControl();

    for (const control of nativeControls) control.disabled = true;
  syncOpenPosts();
  listenForAppLinks();
    listenForTabShortcuts();

    bindDirectory();
    ui.form.addEventListener('submit', (event) => { event.preventDefault(); void browseSubreddit(); });
    ui.cacheSearchClear.disabled = !ui.cacheSearch.value;
    ui.cacheSearchForm.addEventListener('submit', (event) => {
      event.preventDefault();
      void submitHeaderSearch();
    });
    $('.search-options').addEventListener('toggle', (event) => {
      if (event.currentTarget.open) cancelCacheSearch({ hide: true });
    });
    $('#search-web').addEventListener('click', () => {
      document.querySelector('.search-options').open = false;
      cancelCacheSearch({ hide: true });
      void interactiveSearch(ui.cacheSearch.value.trim(), searchCommunity());
    });
    $('#search-web-back').addEventListener('click', async (event) => {
      const back = event.currentTarget;
      document.querySelector('.search-options').open = false;
      try { await invoke('show_search_results', { label: back.dataset.window }); }
      catch (error) { back.hidden = true; toast(explainError(error)); }
    });
    $('#search-web-inline').addEventListener('click', () => {
      document.querySelector('.search-options').open = false;
      cancelCacheSearch({ hide: true });
      searchWeb(ui.cacheSearch.value.trim(), searchCommunity());
    });
    ['#search-scope', '#search-smart'].forEach((selector) => $(selector).addEventListener('change', () => {
      $('#search-smart').disabled = !['all', 'subreddit'].includes($('#search-scope').value);
      cancelRedditSearch({ clearFeedback: true });
      cancelCacheSearch({ hide: true });
      if (redditSearch && ui.cacheSearch.value.trim()) void submitHeaderSearch();
      else if (selector === '#search-scope' && ui.cacheSearch.value.trim()) scheduleCacheSearch(0);
    }));
    ui.cacheSearch.addEventListener('input', () => {
      document.querySelector('.search-options').open = false;
      ui.cacheSearchClear.disabled = !ui.cacheSearch.value;
      ui.cacheSearchClear.hidden = !ui.cacheSearch.value;
      cancelRedditSearch({ clearFeedback: true });
      scheduleCacheSearch();
    });
    ui.cacheSearchClear.addEventListener('click', () => clearSearch({ focus: true }));
    ui.cacheSearch.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        cancelCacheSearch({ hide: true });
        cancelRedditSearch({ clearFeedback: true });
        if (!ui.browsePanel.hidden) focusFirstListing();
        else ui.cacheSearch.blur();
      } else if (event.key === 'ArrowDown' && !ui.cacheSearchResults.hidden) {
        const first = (ui.cacheSearchResults.classList.contains('exact-community') && ui.cacheSearchList.firstElementChild)
          || $('#community-matches button') || ui.cacheSearchList.querySelector('.cache-search-hit');
        if (first) { event.preventDefault(); first.focus(); }
      }
    });
    ui.cacheSearchRetry.addEventListener('click', () => scheduleCacheSearch(0));
    ui.cacheSearchResults.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        clearSearch({ focus: true });
      }
    });
    document.addEventListener('pointerdown', (event) => {
      keyboardNavigationSequence++;
      const target = event.target instanceof Element ? event.target : null;
      if (!target?.closest('.header-tools')) $('.header-tools').open = false;
      if (!target?.closest('.search-options')) $('.search-options').open = false;
      if (!(event.target instanceof Element) || !event.target.closest('.header-search')) {
        cancelCacheSearch({ hide: true });
      }
    });
    ui.postCacheHours.addEventListener('input', () => {
      cacheSettingsEditSequence++;
      cacheSettingsDirty = true;
      ui.postCacheHours.removeAttribute('aria-invalid');
      ui.cacheSettingsStatus.textContent = 'Unsaved change · apply to update the native cache.';
    });
    ui.postCacheApply.addEventListener('click', () => void applyPostCacheSettings());
    ui.browseRefresh.addEventListener('click', () => {
      let spec;
      try {
        if (normalizeSubreddit(ui.input.value) === activeSubreddit) spec = listingSpecBySubreddit.get(activeSubreddit);
      } catch (_) { /* browseSubreddit reports validation */ }
      void browseSubreddit(ui.input.value, spec);
    });
    ui.favoriteCurrent.addEventListener('click', () => {
      try { toggleFavorite(normalizeSubreddit(ui.input.value)); } catch (_) { /* disabled until valid */ }
    });
    ui.input.addEventListener('input', renderSubreddits);
    ui.subredditOrder.addEventListener('change', () => {
      preferences.subredditOrder = ui.subredditOrder.value;
      savePreferences();
      renderSubreddits();
    });
    ui.subredditGroupFilter.addEventListener('change', renderSubreddits);
    ui.librarySearch.addEventListener('input', () => scheduleLibrarySearch());
    ui.libraryCollectionFilter.addEventListener('change', renderLibrary);
    ui.libraryKindFilter.addEventListener('change', renderLibrary);
    ui.libraryExport.addEventListener('click', () => void exportLibrary());
    ui.libraryImport.addEventListener('click', () => void importLibrary());
    ui.saveLinkButton.addEventListener('click', () => void saveLinkedContent());
    ui.groupSelect.addEventListener('change', () => {
      groupEditDirty = false;
      ui.groupStatus.textContent = '';
      renderGroupEditor();
    });
    for (const field of [ui.groupName, ui.groupSubreddits, ui.groupPostHours, ui.groupPostForever, ui.groupMediaHours, ui.groupMediaForever]) {
      field.addEventListener('input', () => { groupEditDirty = true; });
      field.addEventListener('change', () => { groupEditDirty = true; renderGroupEditor(libraryState.groups.find((item) => item.id === ui.groupSelect.value) || null); });
    }
    ui.groupSave.addEventListener('click', () => void saveGroup());
    ui.groupDelete.addEventListener('click', () => void deleteGroup());
    ui.postSort.addEventListener('change', () => {
      const sort = ui.postSort.value;
      if (redditSearch) {
        void searchReddit(redditSearch.query, sort, redditSearch.period, redditSearch.smart, redditSearch);
        return;
      }
      preferences.postSort = sort;
      savePreferences();
      if (listingBySubreddit.has(activeSubreddit)) void browseSubreddit(`/r/${activeSubreddit}`);
      else renderSortControls();
    });
    ui.topPeriod.addEventListener('change', () => {
      const period = ui.topPeriod.value;
      if (redditSearch) {
        void searchReddit(redditSearch.query, redditSearch.sort, period, redditSearch.smart, redditSearch);
        return;
      }
      preferences.topPeriod = period;
      savePreferences();
      const sort = listingSpecBySubreddit.get(activeSubreddit)?.sort ?? preferences.postSort;
      if (sort === 'top' && listingBySubreddit.has(activeSubreddit)) void browseSubreddit(`/r/${activeSubreddit}`, { sort, period });
      else renderSortControls();
    });
    ui.mediaPresentation.addEventListener('change', () => {
      preferences.mediaPresentation = ui.mediaPresentation.value;
      savePreferences();
      ui.view.querySelectorAll('.media-details').forEach((details) => { details.open = preferences.mediaPresentation === 'inline'; });
    });
    ui.readerTextScale.addEventListener('input', () => {
      preferences.readerTextScale = Math.max(85, Math.min(140, Number(ui.readerTextScale.value) || 100));
      ui.readerTextScaleValue.value = `${preferences.readerTextScale}%`;
      applyAppearance();
      savePreferences();
    });
    ui.readerUiScale.addEventListener('input', () => {
      preferences.readerUiScale = Math.max(85, Math.min(125, Number(ui.readerUiScale.value) || 100));
      ui.readerUiScaleValue.value = `${preferences.readerUiScale}%`;
      applyAppearance();
      savePreferences();
    });
    ui.diagnosticsOpen.addEventListener('click', () => {
      $('.header-tools').open = false;
      if (typeof ui.diagnosticsDialog.showModal === 'function') ui.diagnosticsDialog.showModal();
      else ui.diagnosticsDialog.setAttribute('open', '');
      void refreshAppDiagnostics();
    });
    ui.diagnosticsClose.addEventListener('click', () => {
      if (typeof ui.diagnosticsDialog.close === 'function') ui.diagnosticsDialog.close();
      else ui.diagnosticsDialog.removeAttribute('open');
    });
    ui.diagnosticsDialog.addEventListener('close', focusHeaderTools);
    ui.demo.addEventListener('click', () => void runImport('import_fixture'));
    ui.fileButton.addEventListener('click', () => ui.file.click());
    ui.file.addEventListener('change', async () => {
      const file = ui.file.files && ui.file.files[0];
      ui.file.value = '';
      if (!file) return;
      if (file.size > MAX_IMPORT_BYTES) { toast('File exceeds the 4 MiB import limit.'); return; }
      try {
        const json = await file.text();
        if (new TextEncoder().encode(json).byteLength > MAX_IMPORT_BYTES) { toast('File exceeds the 4 MiB import limit.'); return; }
        let preferredId = null;
        try { const parsed = JSON.parse(json); if (parsed && typeof parsed.id === 'string') preferredId = parsed.id; }
        catch (_) { toast('The selected file is not valid JSON.'); return; }
        await runImport('import_json', { json }, preferredId);
      } catch (error) { toast(`Could not read JSON file: ${explainError(error)}`); }
    });
    ui.clear.addEventListener('click', () => void pruneAll());
    ui.diagnosticsRefresh.addEventListener('click', () => void refreshAppDiagnostics());
    ui.diagnosticsCopy.addEventListener('click', () => void copyDiagnostics());
    ui.diagnosticsExport.addEventListener('click', exportDiagnostics);
    ui.supportExport.addEventListener('click', () => void exportSupportBundle());
    ui.trustRecoveryButton.addEventListener('click', () => void allowProxyCertificate());
    const workspaceTabs = document.querySelector('.workspace-tabs');
    new ResizeObserver(() => {
      document.documentElement.style.setProperty('--workspace-tabs-height', `${preferences.postTabsLayout === 'vertical' ? 0 : workspaceTabs.offsetHeight}px`);
    }).observe(workspaceTabs);
    new ResizeObserver(() => {
      document.documentElement.style.setProperty('--community-tabs-height', `${$('.rail').offsetHeight}px`);
    }).observe($('.rail'));
    new ResizeObserver(() => {
      document.documentElement.style.setProperty('--masthead-height', `${$('.masthead').offsetHeight}px`);
    }).observe($('.masthead'));
    setTab(preferences.tab, false);
    renderSortControls();
    renderSubreddits();
    renderLibrary();

    document.addEventListener('keydown', handleNavigationKeyboard);
    $('#keyboard-help-open').addEventListener('click', () => {
      closeHeaderTools();
      $('#keyboard-help-dialog').showModal();
    });
    $('#keyboard-help-close').addEventListener('click', () => $('#keyboard-help-dialog').close());
    $('#keyboard-help-dialog').addEventListener('close', focusHeaderTools);

    void (async () => {
      try {
        setStatus('Loading local library…');
        const result = await invoke('snapshot');
        await receiveSnapshot(result);
        await loadLibraryState({ quiet: true });
        setStatus(`${result.threads.length} local posts`, 'ready');
        const position = result.position;
        const persistedTab = preferences.postTabs.find((tab) => tab.id === preferences.activePostId)
          || (preferences.postTabs.length ? preferences.postTabs[preferences.postTabs.length - 1] : null);
        const restoreId = persistedTab ? persistedTab.id : (legacyPostTabsPreference && position ? position[0] : null);
        if (restoreId) {
          const anchor = (persistedTab && persistedTab.anchor) || (position && position[0] === restoreId ? position[1] : restoreId);
          await selectThread(restoreId, anchor, preferences.tab === 'reader', persistedTab && persistedTab.cachedOnly ? 'restore' : 'normal');
        }
      } catch (error) {
        setStatus('Could not load the local library', 'error');
        setReaderMessage(`Could not load local posts: ${explainError(error)}`, true);
        setFeedback(`Local library error. Retry the refresh after checking storage. ${explainError(error)}`, true, () => void refreshLocal());
      } finally {
        for (const control of nativeControls) control.disabled = false;
        renderGroupEditor();
        appLinksReady = true;
        requestAppLinkDrain();
      }
    })();
  }

  configure();
})();
