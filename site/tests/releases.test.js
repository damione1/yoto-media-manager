import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {parseRelease, fetchReleaseRecord, downloadTargets} from '../releases.js';
const record = JSON.parse(readFileSync(new URL('./fixtures/release.json', import.meta.url)));
const legacy = structuredClone(record);
for (const key of Object.keys(legacy.downloads)) legacy.downloads[key] = legacy.downloads[key].replace('/Spool-', '/YotoMediaManager-');

test('published installers have exact version, platform and architecture', () => {
  const release = parseRelease(record);
  assert.equal(release.version, record.tag.replace(/^v/, ''));
  assert.deepEqual(Object.values(release.downloads).map(d => [d.platform,d.architecture]),
    [['macos','arm64'],['macos','x86_64'],['windows','x86_64']]);
  for (const alter of [r => r.tag='v9.9.9', r => r.downloads.mac=legacy.downloads.mac,
    r => r.downloads.mac=r.downloads.mac.replace('/spool/','/another/'), r => delete r.downloads.windows,
    r => r.downloads.extra=r.downloads.mac, r => r.downloads.mac+='?tracking=1',
    r => r.downloads.mac=r.downloads.mac.replace('github.com','example.com'), r => r.tag='v1.2.3-beta']) {
    const bad = structuredClone(record); alter(bad); assert.throws(() => parseRelease(bad));
  }
});

test('release resolution refuses incomplete or prerelease assets', async () => {
  const original = globalThis.fetch;
  const release = {tag_name:record.tag,draft:false,prerelease:false,
    assets:Object.entries(downloadTargets).map(([key,target]) => ({name:target.filename,size:10,browser_download_url:record.downloads[key]}))};
  try {
    globalThis.fetch = async () => ({ok:true,json:async () => release});
    assert.deepEqual(await fetchReleaseRecord('test-token'),record);
    release.prerelease=true;
    await assert.rejects(fetchReleaseRecord('test-token'), /stable/);
    release.prerelease=false; release.assets.pop();
    await assert.rejects(fetchReleaseRecord('test-token'), /exactly one/);
  } finally { globalThis.fetch=original; }
});


test('credential-free builds verify public redirects without using the API', async () => {
  const original=globalThis.fetch; let missing=false; const requests=[];
  try {
    globalThis.fetch=async (url,options) => {
      requests.push({url,method:options.method});
      const latest=url.endsWith('/releases/latest');
      return {status: missing && !latest ? 404 : 302,headers:new Headers({location:latest
        ? 'https://github.com/damione1/spool/releases/tag/'+record.tag
        : 'https://release-assets.githubusercontent.com/verified-asset'})};
    };
    assert.deepEqual(await fetchReleaseRecord(''),record);
    assert.equal(requests.length,4);
    assert.ok(requests.every(r=>r.method==='HEAD' && !r.url.includes('api.github.com')));
    missing=true; await assert.rejects(fetchReleaseRecord(''),/Cannot verify/);
  } finally {globalThis.fetch=original;}
});

test('releases published before the rename resolve to their previous installer names', async () => {
  assert.deepEqual(Object.values(parseRelease(legacy).downloads).map(d => new URL(d.url).pathname.split('/').at(-1)),
    Object.values(downloadTargets).map(t => t.filenames[1]));
  const original = globalThis.fetch;
  try {
    const assets = [...Object.entries(downloadTargets).map(([key,target]) =>
      ({name:target.filenames[1],size:10,browser_download_url:legacy.downloads[key]})),
      {name:downloadTargets.mac.filename,size:10,browser_download_url:record.downloads.mac}];
    globalThis.fetch = async () => ({ok:true,json:async () => ({tag_name:record.tag,draft:false,prerelease:false,assets})});
    assert.deepEqual(await fetchReleaseRecord('test-token'), legacy);

    const requests = [];
    globalThis.fetch = async (url,options) => {
      requests.push(url);
      if (url.endsWith('/releases/latest')) {
        return {status:302,headers:new Headers({location:'https://github.com/damione1/spool/releases/tag/'+record.tag})};
      }
      const published = url.includes('/YotoMediaManager-');
      return {status:published ? 302 : 404,headers:new Headers(published ? {location:'https://release-assets.githubusercontent.com/verified-asset'} : {})};
    };
    assert.deepEqual(await fetchReleaseRecord(''), legacy);
    assert.equal(requests.length, 7);
    assert.ok(requests.every(url => url.startsWith('https://github.com/damione1/spool/')));
  } finally { globalThis.fetch = original; }
});
