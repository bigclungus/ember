import {writeFileSync} from 'node:fs';
import {sources} from './template-sources.mjs';

writeFileSync('build/web/template-sources.js', 'export const templates = ' + JSON.stringify(sources) + ';\n');
