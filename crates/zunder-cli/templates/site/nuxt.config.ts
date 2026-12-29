import { readFileSync } from 'node:fs';
import site from '../../site.json';

const manifest = new URL(
  './node_modules/@kirchdev/duxt/package.json',
  import.meta.url
);
const { version } = JSON.parse(readFileSync(manifest, 'utf8'));
if (version !== '0.28.0') {
  throw new Error(`Unsupported duxt ${version}. Install locked duxt 0.28.0.`);
}

export default defineNuxtConfig({
  extends: ['@kirchdev/duxt'],
  hooks: {
    'content:file:afterParse'({ collection, content }) {
      if (!collection.name.endsWith('_install')) return;
      // MDC appends a newline to fenced code. Duxt copies the pre's code prop verbatim.
      for (const [tag, , ...blocks] of content.body.value) {
        if (tag !== 'code-group') continue;
        for (const [type, props] of blocks) {
          if (type === 'pre') props.code = props.code.replace(/\n$/, '');
        }
      }
    }
  },
  site: { url: site.url },
  compatibilityDate: '2026-01-01'
});
