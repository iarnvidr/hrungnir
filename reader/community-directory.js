// Local suggestions for the bundled reader. Only names from captured posts and
// the optional read-only directory are persisted. Search text stays transient.
window.communityDirectory = (() => {
  const valid = value => typeof value === 'string' && /^[a-z0-9_]{2,21}$/i.test(value) &&
    !/^(?:u_|saved_links$)/i.test(value);
  const normalize = name => name.toLowerCase().replace(/[\s_]+/g, '');
  const seed = (window.hrungnirCommunityNames || []).map(name => [name, normalize(name)]);
  const key = 'hrungnir.communities.v1';
  const aliases = {
    soccer: 'football futbol', gaming: 'games videogames', worldnews: 'international news',
    Denmark: 'danmark dansk danish', copenhagen: 'københavn kobenhavn', programming: 'coding',
    travel: 'tourism trips', selfhosted: 'homelab', OpenAI: 'ai', ChatGPT: 'openai',
    LocalLLaMA: 'llm', ClaudeAI: 'anthropic', SteamDeck: 'handheld', formula1: 'f1',
    MapPorn: 'maps', EarthPorn: 'landscape', nba: 'basketball', nfl: 'football'
  };
  let saved = {};
  try { saved = JSON.parse(localStorage.getItem(key) || '{}') || {}; } catch (_) {}
  const learned = new Set(Array.isArray(saved.local) ? saved.local.filter(valid) : []);
  let remote = Array.isArray(saved.remote) ? saved.remote.filter(valid) : [];
  function persist() {
    try { localStorage.setItem(key, JSON.stringify({ local: [...learned], remote })); } catch (_) {}
  }
  function observe(rows) {
    let changed = false;
    for (const row of rows || []) {
      if (!valid(row?.subreddit)) continue;
      const name = row.subreddit.toLowerCase();
      if (learned.has(name)) continue;
      learned.add(name);
      if (learned.size > 20000) learned.delete(learned.values().next().value);
      changed = true;
    }
    if (changed) persist();
  }
  function replaceRemote(names) {
    if (!Array.isArray(names)) return;
    remote = names.filter(valid).slice(0, 50000);
    persist();
  }
  function nearby(a, b) {
    if (Math.abs(a.length - b.length) > 1) return false;
    let i = 0;
    while (i < a.length && a[i] === b[i]) i++;
    if (a.length !== b.length) return a.length > b.length ?
      a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1);
    return a.slice(i + 1) === b.slice(i + 1) ||
      (a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2));
  }
  function lookup(value, favorites, recent, limit) {
    const query = normalize(value.replace(/^(?:r\s+|\/?r\/)/i, '').replace(/\/$/, ''));
    if (!query || query.length > 22 || !/^[\p{L}0-9]+$/u.test(query)) return [];
    const buckets = Array.from({length: 14}, () => []);
    function add(name, text, weight, reason) {
      const bucket = text === query ? 0 : text.startsWith(query) ? 5 :
        query.length >= 3 && text.includes(query) ? 12 :
        query.length >= 4 && nearby(text, query) ? 13 : -1;
      if (bucket < 0) return;
      const group = buckets[bucket < 10 ? bucket + weight : bucket];
      if (group.length < limit) group.push({ name, reason: bucket === 13 ? 'Similar' : reason });
    }
    for (const [list,rank,label] of [[favorites,0,'Starred'],[recent,1,'Recent'],
      [learned,2,'On this Mac'],[remote,3,'Server']]) {
      for (const name of list) if (valid(name)) add(name,normalize(name),rank,label);
    }
    for (const [name,terms] of Object.entries(aliases)) {
      add(name,normalize(name),4,'');
      if (terms.split(' ').includes(query)) buckets[8].push({name,reason:'Related'});
    }
    for (const [name,text] of seed) add(name,text,4,'');
    const seen = new Set(), result = [];
    for (const group of buckets) for (const hit of group) {
      const id = hit.name.toLowerCase();
      if (!seen.has(id)) { seen.add(id); result.push(hit); }
      if (result.length === limit) return result;
    }
    return result;
  }
  return { observe, replaceRemote, lookup };
})();
