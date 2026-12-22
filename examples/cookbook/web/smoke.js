import { chromium } from 'playwright-core';
import { preview } from 'vite';

const server = await preview({ preview: { host: '127.0.0.1', port: 0 } });
try {
    const browser = await chromium.launch({ channel: 'chrome' });
    try {
        const page = await browser.newPage();
        page.on('pageerror', error => console.error(error));
        await page.goto(server.resolvedUrls.local[0]);
        await page.getByText('Valid measure', { exact: true }).waitFor();
    } finally {
        await browser.close();
    }
} finally {
    await server.close();
}
