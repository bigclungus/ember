import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const zip = 'Ember-macos-arm64.zip';
const sums = 'SHA256SUMS';

// This job can never create a release or replace a published binary. A retry
// after an interrupted checksum upload can rebuild the manifest from GitHub.
export function attachMac(client, tag, sha) {
  if (!/^ide-v\d+\.\d+\.\d+$/.test(tag) || !/^[0-9a-f]{40}$/.test(sha) || client.commit(tag) !== sha)
    throw Error('Release tag does not match the tested commit');
  let assets = client.assets(tag);
  if (!assets.some(a => a.name === zip)) {
    client.upload(zip);
    assets = client.assets(tag);
  }
  if (!assets.some(a => a.name === zip)) throw Error('Missing Mac upload');
  const manifest = assets.filter(a => a.name !== sums).map(({name, digest}) => {
    if (!/^sha256:[0-9a-f]{64}$/.test(digest) || !/^[a-zA-Z0-9_.-]+$/.test(name))
      throw Error('Invalid release asset metadata');
    return digest.slice(7)+'  '+name+'\n';
  }).sort().join('');
  const digest = 'sha256:'+createHash('sha256').update(manifest).digest('hex');
  if (assets.find(a => a.name === sums)?.digest !== digest) client.upload(sums, manifest);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const tag = 'ide-v'+process.env.IDE_VERSION;
  const repo = process.env.GITHUB_REPOSITORY;
  const gh = (...args) => execFileSync('gh',args,{encoding:'utf8'}).trim();
  attachMac({
    commit: () => gh('api','repos/'+repo+'/commits/'+tag,'--jq','.sha'),
    assets: () => JSON.parse(gh('api','repos/'+repo+'/releases/tags/'+tag,'--jq','.assets')),
    upload(name, data) {
      if (name === sums) writeFileSync(sums,data);
      gh('release','upload',tag,name,'--repo',repo,...(name === sums ? ['--clobber'] : []));
    },
  }, tag, process.env.RELEASE_SHA);
}
