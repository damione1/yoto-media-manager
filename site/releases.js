// SPDX-License-Identifier: GPL-3.0-or-later
export const repository = 'https://github.com/damione1/spool';
const repositoryPath = new URL(repository).pathname;

// Releases published before the rename still carry the previous asset prefix.
export const assetPrefixes = Object.freeze(['Spool', 'YotoMediaManager']);

const target = (suffix, platform, architecture) => Object.freeze({
  filename: `${assetPrefixes[0]}-${suffix}`,
  filenames: Object.freeze(assetPrefixes.map(prefix => `${prefix}-${suffix}`)),
  platform, architecture,
});

export const downloadTargets = Object.freeze({
  mac: target('macOS-AppleSilicon.dmg', 'macos', 'arm64'),
  macIntel: target('macOS-Intel.dmg', 'macos', 'x86_64'),
  windows: target('Windows-setup.exe', 'windows', 'x86_64'),
});

const assetSets = assetPrefixes.map((_, index) =>
  Object.fromEntries(Object.entries(downloadTargets).map(([key, target]) => [key, target.filenames[index]])));

export function parseRelease(record) {
  if (record.schemaVersion !== 1 || !/^v?\d+\.\d+\.\d+$/.test(record.tag) ||
      Object.keys(record.downloads || {}).sort().join(',') !== Object.keys(downloadTargets).sort().join(',')) {
    throw new Error('Invalid published website release metadata');
  }
  const urls = Object.fromEntries(Object.keys(downloadTargets).map(key => [key, new URL(record.downloads[key])]));
  const belongs = names => Object.entries(urls).every(([key, url]) => url.origin === 'https://github.com' &&
    url.pathname === `${repositoryPath}/releases/download/${record.tag}/${names[key]}` && !url.search && !url.hash);
  if (!assetSets.some(belongs)) throw new Error('Installers do not belong to the recorded release');
  const downloads = Object.fromEntries(Object.entries(downloadTargets).map(([key, target]) =>
    [key, {url:urls[key].href, platform:target.platform, architecture:target.architecture, channel:'stable'}]));
  return {tag:record.tag, version:record.tag.replace(/^v/, ''), downloads};
}

// Cloudflare builds have no GitHub credential. Public release redirects avoid
// the shared unauthenticated API quota while still verifying every installer.
async function publicReleaseRecord() {
  const options = {method:'HEAD', redirect:'manual'};
  const latest = await fetch(repository + '/releases/latest', {...options, signal:AbortSignal.timeout(15000)});
  const tagUrl = new URL(latest.headers.get('location') || '', repository);
  const tag = tagUrl.pathname.replace(repositoryPath + '/releases/tag/', '');
  if (latest.status !== 302 || tagUrl.origin !== 'https://github.com' ||
      tagUrl.pathname !== repositoryPath + '/releases/tag/' + tag || !/^v?\d+\.\d+\.\d+$/.test(tag)) {
    throw new Error('Cannot resolve the public stable release redirect');
  }
  for (const names of assetSets) {
    const entries = await Promise.all(Object.entries(names).map(async ([key, filename]) => {
      const url = repository + '/releases/download/' + tag + '/' + filename;
      const response = await fetch(url, {...options, signal:AbortSignal.timeout(15000)});
      const destination = response.headers.get('location');
      const verified = response.status === 302 && destination &&
        new URL(destination).origin === 'https://release-assets.githubusercontent.com';
      return verified ? [key, url] : null;
    }));
    if (entries.every(Boolean)) {
      const record = {schemaVersion:1, tag, downloads:Object.fromEntries(entries)};
      parseRelease(record);
      return record;
    }
  }
  throw new Error(`Cannot verify the published installers of ${tag}`);
}

export async function fetchReleaseRecord(token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN) {
  if (!token) return publicReleaseRecord();
  const headers = {Accept:'application/vnd.github+json', 'User-Agent':'spool-website-build', Authorization:`Bearer ${token}`};
  const response = await fetch(`https://api.github.com/repos${repositoryPath}/releases/latest`, {
    headers, signal:AbortSignal.timeout(15000),
  });
  if (!response.ok) throw new Error(`Cannot resolve the published release (${response.status})`);
  const release = await response.json();
  if (release.draft || release.prerelease || !Array.isArray(release.assets)) throw new Error('Expected a published stable release');
  const find = filename => release.assets.filter(asset => asset.name === filename && asset.size > 0);
  const names = assetSets.find(set => Object.values(set).every(filename => find(filename).length === 1));
  if (!names) throw new Error(`Expected exactly one published copy of each installer in ${release.tag_name}`);
  const downloads = Object.fromEntries(Object.entries(names).map(([key, filename]) => [key, find(filename)[0].browser_download_url]));
  const record = {schemaVersion:1, tag:release.tag_name, downloads};
  parseRelease(record);
  return record;
}
