import {readFileSync, readdirSync} from 'node:fs';

// Bundle the checked TypeScript as source. No template runs during installation.
export const sources: Record<string,string> = {};
for (const file of readdirSync('web/templates').filter(f => f.endsWith('.ts'))) {
  sources[file.slice(0,-3)] = readFileSync('web/templates/' + file, 'utf8').replace('../sdk.js','./sdk');
}
const video = readFileSync('web/text720.ts','utf8');
sources.Text720 = video.split('\n')[0].replace('./sdk.js','./sdk') + '\n\n' +
  video.slice(video.indexOf('const palette ='), video.indexOf('export function demo720'))
    .replace('export const text720 =', 'export default').trimEnd() + '\n';
