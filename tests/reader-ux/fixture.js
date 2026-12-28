(() => {
  const threads = Array.from({ length: 28 }, (_, i) => ({
    id: `t3_${i === 0 ? 'article' : i === 1 ? 'video' : i === 2 ? 'discussion' : `fixture${i}`}`,
    title: i === 0 ? 'A readable article about the next space mission' : i === 1 ? 'Match highlights with audio' : i === 2 ? 'Season five episode discussion threads' : `Reader fixture ${i}: another story to read`,
    subreddit: i % 2 ? 'soccer' : 'space',
    comment_count: i + 3,
    body: i === 2 ? 'Season five\n\nEpisode one (https://www.reddit.com/r/space/comments/episode/one/)' : '',
    flair: i % 3 === 0 ? 'News' : i % 3 === 1 ? 'Match Clip' : 'Discussion',
    comments: [], missing: [], captured_at: Math.floor(Date.now() / 1000), source: 'proxy', comments_status: 'not_loaded',
    permalink: `https://www.reddit.com/r/${i % 2 ? 'soccer' : 'space'}/comments/${i === 0 ? 'article' : i === 1 ? 'video' : i === 2 ? 'discussion' : `fixture${i}`}/title/`,
    link_url: i === 2 ? 'https://www.reddit.com/r/space/comments/discussion/title/' : i === 1 ? 'https://v.redd.it/fixture/' : `https://example.org/story${i}`,
    thumbnail_url: 'https://b.thumbs.redditmedia.com/fixture.jpg', media_urls: [],
  }));
  const popularThreads = threads.map((thread, index) => ({ ...thread, subreddit: ['news', 'technology', 'science', 'worldnews'][index % 4] }));
  const calls = [], completed = [], posts = new Map(), articles = new Map();
  const articleDisk = new Map(), articleErrors = new Set(), articleCompleted = [];
  const libraryFocus = localStorage.getItem('reader-ux.library-focus') === '1';
  let library = { items: libraryFocus ? [{ id: threads[0].id, kind: 'post', thread: threads[0], media: [] }] : [], groups: [] };
  const libraryImport = { mode: 'cancel', failRead: false, holdRead: false, releaseRead: null };
  const prefs = { tab: 'browse', theme: 'classified', lastSubreddit: 'popular', listings: { popular: threads.map(t => t.id) } };
  if (!localStorage.getItem('offline-reader.preferences.v1')) localStorage.setItem('offline-reader.preferences.v1', JSON.stringify(prefs));
  const hints = { t3_video: { kind: 'video', count: 1 } };
  const snap = (rows = threads) => ({ threads: structuredClone(rows), diagnostics: {}, position: JSON.parse(localStorage.getItem('reader-ux.snapshot-position') || 'null'), media_hints: hints, link_previews: {}, focused_comment_ids: [...search.focusedCommentIds] });
  const wait = (map, id) => new Promise(resolve => map.set(id, resolve));
  const listeners = new Map();
  const updates = { available: null, failCheck: false, failInstall: false };
  const search = {
    rows: threads, hits: [], error: false, comments: null, searchPage: null, searchPageCalls: [], holdSearchPage: false, releaseSearchPage: null, completedSearchPages: 0, searchPageExpired: false,
    failCommunity: null, failAllRedirect: false, holdCommunityFor: null, completedCommunities: [], exhaustedSpaceListing: false,
    cacheError: false, holdCache: false, completedCacheQueries: [],
    holdDiagnostics: false, diagnosticOperations: [], holdCommunityReplyFor: null,
      enablePaging: false, pageError: false, pageExpired: false, freshCursorNext: false, holdPage: false, holdPageReply: false, pageCalls: [], repeatCursor: false,
      refreshError: false, refreshNotLoaded: false, refreshHold: false, refreshedComments: null, refreshedMediaUrls: null, provideMedia: false,
      focusedCommentIds: [], commentPage: null, holdCommentPage: false, releaseCommentPage: null, completedCommentPages: 0, holdSavePosition: false, releaseSavePosition: null,
      streamCandidateCalls: [], streamPlayCalls: [], streamPlayRejectOnce: false,
  };
  const listingPages = new Map();
  const listingScope = ({ subreddit, sort, top_period }) =>
    `https://www.reddit.com/r/${subreddit}/${sort}/${sort === 'top' ? `?t=${top_period}` : ''}`;
  window.__ux = { mediaHints: hints, calls, completed, posts, articles, articleDisk, articleErrors, articleCompleted, threads, popularThreads, updates, search, libraryImport,
    emit: (name, payload) => listeners.get(name)?.({payload}),
    releasePost: id => posts.get(id)?.(), releaseArticle: id => articles.get(id)?.() };
  const nativeCanPlayType = HTMLMediaElement.prototype.canPlayType;
  HTMLMediaElement.prototype.canPlayType = function (type) {
    return String(type).includes('mpegurl') ? 'maybe' : nativeCanPlayType.call(this, type);
  };
  HTMLMediaElement.prototype.play = function () {
    search.streamPlayCalls.push(this);
    if (search.streamPlayRejectOnce) {
      search.streamPlayRejectOnce = false;
      const error = new Error('Playback requires a direct gesture');
      error.name = 'NotAllowedError';
      return Promise.reject(error);
    }
    this.dispatchEvent(new Event('playing'));
    return Promise.resolve();
  };
  const mediaSrc = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'src');
  Object.defineProperty(HTMLMediaElement.prototype, 'src', {
    configurable: true,
    get() { return this.dataset.uxStreamSrc || mediaSrc.get.call(this); },
    set(value) {
      if (this.getAttribute('aria-label') === 'Reddit video stream player' || this.classList.contains('comment-player')) this.dataset.uxStreamSrc = String(value);
      else mediaSrc.set.call(this, value);
    },
  });
  window.__TAURI__ = {
    event: { listen: async (name, callback) => { listeners.set(name, callback); return () => listeners.delete(name); } },
    core: { invoke: async (command, args = {}) => {
      calls.push({ command, args });
      if (command === 'app_update_version') return '0.6.9';
      if (command === 'check_for_updates') {
        if (updates.holdCheck) await new Promise(resolve => { updates.releaseCheck = resolve; });
        if (updates.failCheck) throw new Error('Network unavailable');
        return { current_version: '0.6.9', available: updates.available };
      }
      if (command === 'install_update') {
        if (updates.holdInstall) await new Promise(resolve => { updates.releaseInstall = resolve; });
        if (updates.failInstall) throw new Error('Signature verification failed');
        return null;
      }
      if (command === 'restart_updated_app') return null;
      if (command === 'community_directory') return ['directory_fixture', 'not/a/name'];
      if (command === 'snapshot') return snap();
      if (command === 'video_stream_candidate') {
        search.streamCandidateCalls.push({ ...args });
        return 'https://v.redd.it/fixture/HLSPlaylist.m3u8';
      }
      if (command === 'open_web_link') return 'web-link-fixture';
      if (command === 'interactive_search') return 'web-search-fixture';
      if (command === 'show_search_results') return null;
      if (command === 'search_web') {
        if (search.verifyWeb) throw new Error('DuckDuckGo requested verification.');
        return threads.slice(0, 2).filter(t => !args.subreddit || t.subreddit === args.subreddit).map(t => ({
          link: { kind: 'post', id: t.id, subreddit: t.subreddit, url: t.permalink, anchor: null, sort: 'hot', top_period: 'day' },
          title: t.title, snippet: '<b>DuckDuckGo snippet</b>',
        }));
      }
      if (command === 'search_feed') {
        const rows = args.subreddit === 'popular' ? search.rows : search.rows.filter(t => t.subreddit === args.subreddit);
        const result = snap(rows);
        result.diagnostics.feed_scanned = 53;
        return result;
      }
      if (command === 'search_reddit') {
        if (search.hold) await new Promise(resolve => { search.release = resolve; });
        if (search.error) throw new Error(typeof search.error === 'string' ? search.error : 'Search source unavailable');
        const snapshot = snap(args.subreddit ? search.rows.filter(thread => thread.subreddit === args.subreddit) : search.rows);
        return search.searchPage ? { ...snapshot, search_page: search.searchPage } : snapshot;
      }
      if (command === 'fetch_search_page') {
        search.searchPageCalls.push({ ...args });
        if (search.holdSearchPage) await new Promise(resolve => { search.releaseSearchPage = resolve; });
        search.completedSearchPages++;
        if (search.searchPageExpired) throw new Error('Search cursor expired; start the search again');
        return { posts: structuredClone(search.pageRows || []), search_page: { cursor: null, exhausted: true } };
      }
      if (command === 'search_saved_library') return libraryFocus ? [{ id: 't3_article', comment_id: 't1_reply' }] : [];
      if (command === 'set_open_posts') return;
      if (command === 'save_position') {
        if ((libraryFocus && args.anchor === 't1_reply') || args.anchor === search.holdPositionAnchor) {
          if (search.holdSavePosition) {
            try {
              await new Promise((resolve, reject) => {
                search.releaseSavePosition = error => error ? reject(new Error(error)) : resolve();
              });
            } catch (error) {
              search.rejectedPosition = args.anchor;
              throw error;
            }
          }
        }
        search.completedPosition = args.anchor;
        return null;
      }
      if (command === 'search_cache') {
        const rows = structuredClone(search.hits);
        if (search.holdCache) await new Promise(resolve => { search.releaseCache = resolve; });
        if (search.cacheError) throw new Error('Downloaded cache is unavailable');
        search.completedCacheQueries.push({query: args.query, subreddit: args.subreddit});
        return rows;
      }
      if (command === 'open_cached_thread') {
        if (search.packed?.id === args.id) return {snapshot:snap([search.packed]), media:[], cache:{comments_hit:true}};
        const thread = { ...threads.find(thread => thread.id === args.id), comments_status: 'partial_proxy', comments: [{id: 't1_parent', parent_id: args.id, body: 'A cached comment match.'}] };
        if (libraryFocus && args.id === 't3_article') thread.comments.push(
          {id: 't1_reply', parent_id: 't1_parent', body: 'The saved comment match.'},
          {id: 't1_other', parent_id: args.id, body: 'An unrelated parent.'},
          {id: 't1_other_reply', parent_id: 't1_other', body: 'An unrelated reply.'},
        );
        const snapshot = snap([thread]);
        if (search.holdCachedThread) await new Promise(resolve => { search.releaseCachedThread = resolve; });
        search.completedCachedOpens = (search.completedCachedOpens || 0) + 1;
        return {snapshot, media: [], cache: {comments_hit: true, media_hit: true}};
      }
      if (command === 'library_state') {
        const { failRead } = libraryImport;
        const state = library;
        // Hold only the next reply, so a newer read can finish before it.
        if (libraryImport.holdRead) {
          libraryImport.holdRead = false;
          await new Promise(resolve => { libraryImport.releaseRead = resolve; });
          libraryImport.releaseRead = null;
        }
        if (failRead) throw 'Library view unavailable';
        return state;
      }
      if (command === 'import_library_bundle') {
        const { mode, id } = libraryImport;
        if (mode === 'cancel') return null;
        if (mode === 'fail') throw 'Invalid library ZIP';
        const thread = threads.find(thread => thread.id === id);
        library = { ...library, items: [{ id, kind: 'post', collection: 'Backup', keep_forever: true, thread, media: [] }] };
        return mode === 'committed' ? { committed_refresh_error: 'Library view unavailable' } : library;
      }
      if (command === 'get_cache_settings') return { post_cache_hours: 48 };
      if (command === 'set_cache_settings') return snap();
      if (command === 'take_app_links') return search.appLinks?.splice(0) || [];
      if (command === 'open_link_post') {
        const thread = { ...threads.find(thread => thread.permalink === args.url), comments_status: 'partial_proxy', comments: search.comments || [] };
        const snapshot = snap([thread]);
        delete snapshot.focused_comment_ids;
        return { snapshot, media: [] };
      }
      if (command === 'app_diagnostics') {
        if (search.holdDiagnostics) await new Promise(resolve => { search.releaseDiagnostics = resolve; });
        return { report: { active_operations: search.diagnosticOperations } };
      }
      if (command === 'fetch_link_previews') return Object.fromEntries(args.ids.map(id => [id, { kind: id === 't3_video' ? 'video' : 'article', domain: 'example.org', thumbnail: `${location.origin}/${'a'.repeat(64)}/${id}/thumb.png` }]));
      if (command === 'fetch_subreddit') {
        if (search.offlineListing) return snap(search.offlineListing);
        if (args.subreddit === 'all' && search.failAllRedirect) throw new Error('Request to /r/all redirected to a different feed');
        if (search.failCommunity === args.subreddit) throw new Error('Community source unavailable');
        if (search.holdCommunity || search.holdCommunityFor === args.subreddit) await new Promise((resolve, reject) => {
          search.releaseCommunity = error => error ? reject(new Error(error)) : resolve();
        });
        search.completedCommunities.push(args.subreddit);
        const scope = listingScope(args);
        let result;
        if (args.subreddit === 'popular') result = snap(popularThreads);
        else if (args.subreddit === 'space' && search.exhaustedSpaceListing) {
          listingPages.delete(scope);
          result = { ...snap(threads.filter(thread => thread.subreddit === 'space')), listing_page: { cursor: null, exhausted: true } };
        } else if (search.enablePaging) {
          const rows = threads.map(thread => ({ ...thread, subreddit: args.subreddit }));
          const cursor = search.freshCursorNext ? 'fresh-page-1' : 'page-1';
          search.freshCursorNext = false;
          listingPages.set(scope, { cursor, rows });
          result = { ...snap(rows.slice(0, 25)), listing_page: { cursor, exhausted: false } };
        } else result = snap();
        // Delay IPC delivery, not the native scope's cursor replacement.
        if (search.holdCommunityReplyFor === args.subreddit) await new Promise(resolve => { search.releaseCommunityReply = resolve; });
        return result;
      }
      if (command === 'fetch_listing_page') {
        search.pageCalls.push({ ...args });
        if (search.holdPage) await new Promise(resolve => { search.releasePage = resolve; });
        const state = listingPages.get(args.scope);
        if (!state || state.cursor !== args.cursor || (search.pageExpired && args.cursor === 'page-1')) {
          throw new Error('Listing cursor expired; refresh the listing.');
        }
        if (search.pageError) throw new Error('Reddit acquisition timed out; cached content is preserved');
        const { rows } = state;
        let result;
        if (args.cursor === 'page-1' || args.cursor === 'fresh-page-1') {
          state.cursor = search.repeatCursor ? args.cursor : (args.cursor === 'fresh-page-1' ? 'fresh-page-2' : 'page-2');
          result = {
            posts: [
              { ...rows[0], body: '', comments: [], missing: [], comments_status: 'not_loaded', comment_count: 30 },
              rows[24], rows[25], rows[26],
            ],
            listing_page: { cursor: state.cursor, exhausted: false },
          };
        } else if (args.cursor === 'page-2' || args.cursor === 'fresh-page-2') {
          listingPages.delete(args.scope);
          result = {
            posts: [rows[26], rows[27]],
            media_hints: { t3_fixture27: { kind: 'video', count: 1 } },
            listing_page: { cursor: null, exhausted: true },
          };
        } else throw new Error('Unknown fixture cursor');
        if (search.holdPageReply) await new Promise(resolve => { search.releasePageReply = resolve; });
        return result;
      }
      if (command === 'fetch_comment_video') {
        if (args.cached_only) return null;
        if (args.comment_id === 't1_missing') throw new Error('Removed');
        return {kind:'video', name:'asset-0.mp4', url:`http://127.0.0.1:8080/${'a'.repeat(64)}/t3_comment_article_clip/asset-0.mp4`};
      }
      if (command === 'fetch_comment_listing') {
        if (search.holdRanking) await new Promise(resolve => { search.releaseRanking = resolve; });
        if (search.failRanking) throw new Error('Comments temporarily unavailable');
        const page = search.rankingPages?.shift();
        if (!page) throw new Error('Unexpected discussion request');
        const thread = { ...threads.find(t => t.id === args.id), comments_status: 'partial_proxy', comments: page };
        return {snapshot:{...snap([thread]), focused_comment_ids: []}, media:[]};
      }
      if (command === 'fetch_comment_page') {
        if (search.holdCommentPage) await new Promise(resolve => { search.releaseCommentPage = resolve; });
        search.completedCommentPages++;
        if (search.emptyBranch === args.comment_id) throw new Error('Focused response had no usable descendants');
        return structuredClone(search.commentPage);
      }
      if (command === 'fetch_thread') {
        if (search.offlineCapture?.id === args.id && args.include_media === false)
          return {snapshot:snap([search.offlineCapture]),media:[],cache:{comments_hit:true}};
        if (args.include_media !== false) {
          if (!search.provideMedia) return new Promise(() => {}); // Simulate a stalled media download.
          const thread = { ...threads.find(t => t.id === args.id), comments_status: 'partial_proxy', comments: search.comments || [] };
          const mediaSnapshot = snap([thread]);
          if (search.mediaFocusedCommentIds) mediaSnapshot.focused_comment_ids = [...search.mediaFocusedCommentIds];
          if (search.holdMedia) await new Promise(resolve => { search.releaseMedia = resolve; });
          return { snapshot: mediaSnapshot, media: [{ kind: 'video', name: 'Fixture clip', url: `https://asset.localhost/${'a'.repeat(64)}/${args.id}/clip.mp4` }], cache: { comments_hit: true, media_hit: true } };
        }
        if (args.refresh) {
          const focusedOwners = [...search.focusedCommentIds];
          const retainedComments = search.frozenRefreshComments;
          if (search.refreshHold) await new Promise(resolve => { search.releaseRefresh = resolve; });
          if (search.refreshNotLoaded) {
            const thread = { ...threads.find(t => t.id === args.id), comments_status: 'not_loaded', comments: [], missing: [] };
            return { snapshot: snap([thread]), media: [], cache: { comments_hit: false, media_hit: false } };
          }
          if (search.refreshError) throw new Error('Reddit comments are unavailable');
          const thread = { ...threads.find(t => t.id === args.id), media_urls: search.refreshedMediaUrls || threads.find(t => t.id === args.id).media_urls, comment_count: 8, comments_status: 'partial_proxy', comments: retainedComments || search.refreshedComments || [
            { id: 't1_parent', parent_id: args.id, body: 'Updated parent comment.' },
            { id: 't1_reply', parent_id: 't1_parent', body: 'A newly downloaded reply.' },
          ] };
          return { snapshot: { ...snap([thread]), focused_comment_ids: focusedOwners }, media: search.refreshedMedia || [], cache: { comments_hit: false, media_hit: true } };
        }
        // Opt in to capturing the ordinary restore before its IPC completion.
        const heldSnapshot = search.capturePostBeforeRelease ? snap([{ ...threads.find(t => t.id === args.id), comments_status: 'partial_proxy', comments: search.comments || [] }]) : null;
        await wait(posts, args.id);
        completed.push(args.id);
        const thread = { ...threads.find(t => t.id === args.id), comments_status: 'partial_proxy', comments: search.comments || [{ id: 't1_parent', parent_id: args.id, body: 'A useful discussion, available before the video finishes.' }] };
        return { snapshot: heldSnapshot || snap([thread]), media: [], cache: { comments_hit: Boolean(heldSnapshot), media_hit: false } };
      }
      if (command === 'fetch_link_article') {
        const source = threads.find(t => t.id === args.id)?.link_url;
        if (typeof args.cached_only !== 'boolean' || args.expected_source !== source) throw new Error('Article IPC omitted mode or expected source');
        if (args.cached_only) {
          if (articleErrors.has(args.id)) throw new Error('Local article database unavailable');
          const body = articleDisk.get(args.id);
          return body ? { status: 'loaded', source, title: 'The cached article', body, url: source, cached: true } : { status: 'cache_miss' };
        }
        await wait(articles, args.id);
        articles.delete(args.id);
        articleCompleted.push(args.id);
        return { status: 'loaded', source, title: 'The next space mission', body: Array.from({length: 16}, (_, i) => `Paragraph ${i + 1}. A synthetic article used to check stable expansion, readable line length and shared article rendering. This content belongs in both the listing and the opened post.`).join('\n\n'), url: 'https://example.org/story', cached: false };
      }
      if (command === 'save_cached_content') return library;
      if (command === 'save_offline_post') {
        const thread = search.commentPage.thread;
        if (thread.id !== args.id) throw new Error('Uncached test post');
        search.packed = thread;
        library.items.push({id:args.id,kind:'post',thread,media:[],collection:'Offline',keep_forever:false});
        return thread.comments.length;
      }
      if (command === 'save_library_post') {
        if (args.keep_forever) search.focusedCommentIds = [];
        const thread = { ...threads.find(t => t.id === args.id), comments_status: 'partial_proxy', comments: [], missing: [] };
        library = { ...library, items: [{ id: args.id, kind: 'post', collection: args.collection, keep_forever: args.keep_forever, thread, media: [] }] };
        return library;
      }
      if (command === 'remove_library_item') { library = { ...library, items: [] }; return library; }
      if (command === 'validate_cached_media') return false;
      return null;
    } },
  };
})();
