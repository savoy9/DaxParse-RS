import { build } from 'esbuild';
import { chromium } from 'playwright-core';

// Resolve the consumer's installed tarball, not the workspace's self-reference.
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
