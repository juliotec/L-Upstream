// Turns the repository's own documents (content-pages.ts) into site pages: their links rewritten for the site, then
// the page's own presentation (install cards, issue cards, graphics settings, the mods page's card).
import { existsSync, readdirSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { createMarkdownProcessor } from '@astrojs/markdown-remark';
import { contentPages, pageDescriptions, pageForSource } from '../content-pages.ts';
import { editUrl, siteUrl, sourceUrl } from '../site.ts';
import { repositoryAssets } from './assets.ts';
import { formatInstallHub } from './format-install.ts';
import { formatGraphicsSettings, readManifests } from './graphics-settings.ts';
import { formatCommonIssues } from './format-common-issues.ts';
import { formatModsGuide } from './format-mods.ts';

// Astro runs from website/; the documents are in the repository around it.
export const repoRoot = path.resolve('..');
const repoFile = (file: string) => path.join(repoRoot, file);

// Repository files the site serves itself (copied into public/ by the repoAssets integration).
const publicAssets = repositoryAssets;

/** Every file a page is made from, for rebuilding the pages when one changes in dev. */
// (the Insert menu's rows: the settings with a place in the menu of every game's system mods, and of each game's own)
const modFolders = ['game/mods', ...readdirSync(repoFile('games')).sort().map(game => `games/${game}/mods`)]
  .filter(dir => existsSync(repoFile(dir)));
const gameMenu = modFolders.flatMap(dir => readdirSync(repoFile(dir)).map(name => `${dir}/${name}/mod.toml`))
  .filter(file => existsSync(repoFile(file)))
  .sort((a, b) => a.split('/').at(-2)!.localeCompare(b.split('/').at(-2)!));
/** The manifests the settings page is laid out by, read. */
export const menuManifests = async () =>
  readManifests(await Promise.all(gameMenu.map(file => readFile(repoFile(file), 'utf8'))));
export const sourceFiles = [...new Set([...Object.values(contentPages), ...gameMenu])].map(repoFile);
export function isSourceFile(file: string): boolean {
  return sourceFiles.includes(path.resolve(file));
}

function urlFor(value: string, source: string) {
  // The documents link to the site with its full address, which also works on Forgejo; on the site itself, a path.
  if (value.startsWith(siteUrl + '/')) return value.slice(siteUrl.length);
  if (!value || value.startsWith('/') || /^(?:[a-z]+:|\/\/|#)/i.test(value)) return value;
  const hashAt = value.indexOf('#');
  const fragment = hashAt < 0 ? '' : value.slice(hashAt);
  const pathname = hashAt < 0 ? value : value.slice(0, hashAt);
  const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(source), pathname));
  const page = pageForSource.get(resolved);
  if (page !== undefined) return '/' + (page ? `${page}/` : '') + fragment;
  if (Object.hasOwn(publicAssets, resolved)) return '/' + publicAssets[resolved] + fragment;
  return sourceUrl(resolved) + fragment;
}

export function rewriteRepoLinks(text: string, source: string): string {
  // Keep code samples untouched; only rewrite actual prose links and HTML attributes.
  return text.split(/(^```[^\n]*\n[\s\S]*?^```\s*$)/gm).map((chunk) => chunk.startsWith('```') ? chunk : chunk
    .replace(/(!?\[[^\]]*\]\()([^\s)]+)(\))/g, (_, before, url, after) => before + urlFor(url, source) + after)
    .replace(/(\b(?:src|href)=")(?!https?:|#)([^"]+)(")/g, (_, before, url, after) => before + urlFor(url, source) + after),
  ).join('');
}

export interface RepoPage { title: string; description?: string; markdown: string; editUrl: string; tableOfContents?: false }

export async function renderPage(slug: string): Promise<RepoPage> {
  const source = contentPages[slug];
  let text = await readFile(repoFile(source), 'utf8');
  const title = text.match(/^# (.+)$/m)?.[1] || source;
  text = text.replace(/^# .+\n/m, '');
  text = rewriteRepoLinks(text, source);
  if (source === 'docs/user/getting-started.md') text = formatInstallHub(text);
  if (source === 'docs/user/common-issues.md') text = formatCommonIssues(text);
  if (source === 'docs/user/using-mods.md') text = formatModsGuide(text);
  if (source === 'docs/user/updates-and-saves.md') text = '\n<div class="save-transfer-guide">\n\n' + text.trim() + '\n\n</div>\n';
  if (source === 'docs/user/graphics-and-controls.md') {
    text = await formatGraphicsSettings(text, await menuManifests(), await createMarkdownProcessor());
  }
  return { title, description: pageDescriptions[slug], markdown: text, editUrl: editUrl(source),
    // (pages read top to bottom, or with their own way round: no table of contents)
    ...(['docs/user/common-issues.md', 'docs/user/getting-started.md'].includes(source) ? { tableOfContents: false as const } : {}) };
}
