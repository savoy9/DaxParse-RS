import { execFileSync } from 'node:child_process';
import { constants, copyFile, unlink } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { chromium } from 'playwright-core';

// Resolve the consumer's installed tarball, not the workspace's self-reference.
await copyFile(new URL('../examples/format.ts', import.meta.url), 'format.mts', constants.COPYFILE_EXCL);
try {
    execFileSync(process.execPath, [
        fileURLToPath(import.meta.resolve('typescript/bin/tsc')),
        '--strict', '--noEmit', '--module', 'NodeNext', '--target', 'ES2022', 'format.mts',
    ], { stdio: 'inherit' });
} finally {
    await unlink('format.mts');
}

const { outputFiles } = await build({
    stdin: {
        contents: `
            import { check } from './consumer.mjs';
            import bytes from '@daxparse/wasm/wasm';
            await check(bytes);
        `,
        resolveDir: process.cwd(),
    },
    platform: 'browser',
    format: 'esm',
    loader: { '.wasm': 'binary' },
    bundle: true,
    minify: true,
    write: false,
});

const browser = await chromium.launch({ channel: 'chrome' });
try {
    const page = await browser.newPage();
    const url = `data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`;
    await page.evaluate(async moduleUrl => { await import(moduleUrl); }, url);
} finally {
    await browser.close();
}
