import adapter from '@sveltejs/adapter-vercel';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

/** @type {import('@sveltejs/kit').Config} */
const config = {
	preprocess: vitePreprocess(),
	kit: {
		// Runtime Node 22: adapter-vercel menolak build lokal di Node 24
		// ("unsupported Node.js version") bila runtime tidak disebut eksplisit.
		adapter: adapter({ runtime: 'nodejs22.x' })
	}
};

export default config;
