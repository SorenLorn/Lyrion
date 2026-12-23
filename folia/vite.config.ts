import path from 'path';
import { fileURLToPath } from 'url';
import { type ConfigEnv, type UserConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { commandPinyinPlugin } from './dev/pinyin/commandPinyinPlugin.mjs';
import { traditionalLocalePlugin } from './dev/i18n/traditionalLocalePlugin.mjs';
import { webSourcePlugin } from './dev/sources/webSourcePlugin.mjs';
import { icuFoliaDataPlugin } from './dev/icuFolia/icuFoliaDataPlugin.mjs';
import { nebbiaStrokesPlugin } from './dev/nebbia/nebbiaStrokesPlugin.mjs';
import { normalizeBuildCommit, resolveBuildKind, resolveBuildRepo, resolveDevBuildKindOverride } from './dev/build/buildIdentity.mjs';
import { lyricFallbackPlatformsPlugin, resolveLyricFallbackPlatforms } from './dev/build/lyricFallbackPlatforms.mjs';
import { devLyricProxyPlugin } from './dev/lyricRelay/devLyricProxyPlugin.mjs';
import { LYRIC_FALLBACK_PLATFORMS } from './shared/lyricRelay.mjs';
import { execSync } from 'child_process';
import fs from 'fs';

// Lyrion F1-A adaptation of the upstream Folia Major 0.8.4 vite.config.ts.
// Differences from upstream:
// - root is pinned to this directory so the config can be invoked from the Lyrion repo root;
// - build output is ../dist-folia (keeps Lyrion's own dist/ untouched);
// - PWA / Service Worker registration is disabled for the Tauri-hosted build;
// - CDN importmap is stripped from index.html (Tauri CSP script-src 'self').

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const claudeFolder = path.join(__dirname, '.claude');

// The watcher hands its ignore functions native paths, with either separator; path.relative
// compares them case-insensitively on Windows.
function isInClaudeFolder(file: string): boolean {
  const relative = path.relative(claudeFolder, path.resolve(__dirname, file));
  return !path.isAbsolute(relative) && relative !== '..' && !relative.startsWith(`..${path.sep}`);
}

export default async function viteConfig(_config: ConfigEnv): Promise<UserConfig> {
  let commitHash = '';
  if (process.env.VERCEL_GIT_COMMIT_SHA) {
    commitHash = process.env.VERCEL_GIT_COMMIT_SHA.substring(0, 7);
  } else {
    try {
      commitHash = execSync('git rev-parse --short HEAD').toString().trim();
    } catch (e) {
      console.warn('Could not get commit hash:', e);
      commitHash = 'unknown, probably dev version';
    }
  }

  let gitBranch = '';
  if (process.env.VERCEL_GIT_COMMIT_REF) {
    gitBranch = process.env.VERCEL_GIT_COMMIT_REF;
  } else {
    try {
      gitBranch = execSync('git rev-parse --abbrev-ref HEAD').toString().trim();
    } catch (e) {
      console.warn('Could not get git branch:', e);
      gitBranch = 'unknown';
    }
  }

  let commitSuffix = '';
  const canResolveCommitName = /^[0-9a-f]{7,40}$/i.test(commitHash) && !/^0+$/.test(commitHash);
  if (canResolveCommitName) {
    try {
      const controller = new AbortController();
      const timeout = setTimeout(() => controller.abort(), 2000);
      const res = await fetch(`https://namoe.izuna.top/api/namoe?hash=${commitHash}`, {
        signal: controller.signal
      });
      clearTimeout(timeout);

      if (res.ok) {
        const data = await res.json() as { name?: string };
        if (data?.name) {
          commitSuffix = `/${data.name}`;
        }
      }
    } catch (e) {
      // Ignore errors during fetch to prevent build failure
    }
  }
  if (process.env.REQUIRE_COMMIT_NAME === 'true' && canResolveCommitName && !commitSuffix) {
    throw new Error(`Could not resolve the commit name for ${commitHash}`);
  }

  const buildRepo = resolveBuildRepo(process.env, () => execSync('git remote get-url origin', { stdio: ['ignore', 'pipe', 'ignore'] }).toString());
  const buildCommit = normalizeBuildCommit(commitHash);
  const buildKind = resolveDevBuildKindOverride(_config.command, process.env) ?? resolveBuildKind(process.env);

  const appVersionLabel = process.env.APP_VERSION_LABEL?.trim() || 'Realeco';
  const appReleaseChannel = process.env.APP_RELEASE_CHANNEL?.trim().toLowerCase() || 'realeco';
  const dockerStackVersion = process.env.DOCKER_STACK_VERSION?.trim() || '';
  const lyricFallbackPlatforms = resolveLyricFallbackPlatforms(process.env);

  return {
    root: __dirname,
    base: '/',
    worker: {
      format: 'es'
    },
    optimizeDeps: {
      entries: ['*.html'],
      include: ['music-metadata'],
    },
    build: {
      outDir: path.resolve(__dirname, '../dist-folia'),
      emptyOutDir: true,
      rollupOptions: {
        input: {
          main: 'index.html',
          stageClient: 'stage-client.html',
          modExport: 'mod-export.html',
          wallpaperInput: 'wallpaper-input.html',
        },
        output: {
          codeSplitting: {
            groups: [
              { name: 'three', test: /[\\/]node_modules[\\/]three[\\/]/ },
              {
                name: 'lucide-icons',
                test: /[\\/]node_modules[\\/]lucide-react[\\/]dist[\\/]esm[\\/]icons[\\/]/,
                minShareCount: 2,
              },
            ],
          },
          chunkFileNames(chunk) {
            return chunk.moduleIds.some(id => id.includes('/node_modules/lucide-react/dist/esm/icons/'))
              && chunk.moduleIds.length === 1
              ? 'assets/folium-icons/[name]-[hash].js'
              : 'assets/[name]-[hash].js';
          },
        },
      },
    },
    server: {
      port: 3000,
      host: '127.0.0.1',
      watch: {
        ignored: ['**/release/**', '**/models/**', '**/dist-mods/**', isInClaudeFolder],
      },
    },
    plugins: [
      {
        name: 'lyrion-strip-cdn-importmap',
        transformIndexHtml(html) {
          return html.replace(/<script type="importmap">[\s\S]*?<\/script>\s*/i, '');
        },
      },
      devLyricProxyPlugin(),
      commandPinyinPlugin(),
      traditionalLocalePlugin(),
      webSourcePlugin(),
      icuFoliaDataPlugin(),
      nebbiaStrokesPlugin(),
      lyricFallbackPlatformsPlugin({ platforms: lyricFallbackPlatforms }),
      react(),
    ],
    define: {
      '__COMMIT_HASH__': JSON.stringify(commitHash + commitSuffix),
      '__GIT_BRANCH__': JSON.stringify(gitBranch),
      '__BUILD_REPO__': JSON.stringify(buildRepo),
      '__BUILD_COMMIT__': JSON.stringify(buildCommit),
      '__BUILD_KIND__': JSON.stringify(buildKind.kind),
      '__BUILD_HOST__': JSON.stringify(buildKind.host ?? ''),
      '__APP_VERSION__': JSON.stringify(JSON.parse(fs.readFileSync(path.resolve(__dirname, 'package.json'), 'utf-8')).version),
      '__APP_VERSION_LABEL__': JSON.stringify(appVersionLabel),
      '__APP_RELEASE_CHANNEL__': JSON.stringify(appReleaseChannel),
      '__DOCKER_STACK_VERSION__': JSON.stringify(dockerStackVersion),
      '__LYRIC_FALLBACK_PLATFORMS__': JSON.stringify(lyricFallbackPlatforms),
      '__LYRIC_FALLBACK_KNOWN_PLATFORMS__': JSON.stringify(LYRIC_FALLBACK_PLATFORMS)
    },
    resolve: {
      alias: {
        '@': path.resolve(__dirname, './src'),
        '@folia/folium-source-kit': path.resolve(__dirname, './packages/folium-source-kit/src/index.ts'),
        '@folia/lyric-fallback': path.resolve(__dirname, './packages/lyric-fallback/src/index.ts'),
      }
    }
  };
}
