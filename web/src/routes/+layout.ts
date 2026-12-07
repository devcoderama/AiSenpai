// App sepenuhnya client-side (token di localStorage, SSE streaming).
// Matikan SSR supaya tidak ada akses localStorage saat prerender/build.
export const ssr = false;
export const prerender = false;
