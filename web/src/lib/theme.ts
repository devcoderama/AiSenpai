// Sistem tema AiSenpai — mirip ChatGPT: System / Terang / Gelap.
// Preferensi disimpan di localStorage key "aisenpai-theme".
// Nilai efektif diterapkan sebagai data-theme pada <html> (lihat
// script inline di app.html supaya tema sudah benar sebelum paint).
import { browser } from '$app/environment';
import { derived, writable } from 'svelte/store';

export type ThemePref = 'system' | 'light' | 'dark';
export type EffectiveTheme = 'light' | 'dark';

const LS_KEY = 'aisenpai-theme';

function readStoredPref(): ThemePref {
	if (!browser) return 'system';
	try {
		const raw = localStorage.getItem(LS_KEY);
		if (raw === 'light' || raw === 'dark' || raw === 'system') return raw;
	} catch {
		/* abaikan */
	}
	return 'system';
}

function systemTheme(): EffectiveTheme {
	if (!browser) return 'dark';
	return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function resolve(pref: ThemePref): EffectiveTheme {
	return pref === 'system' ? systemTheme() : pref;
}

function applyTheme(effective: EffectiveTheme) {
	if (!browser) return;
	document.documentElement.setAttribute('data-theme', effective);
	const meta = document.querySelector('meta[name="theme-color"]');
	if (meta) meta.setAttribute('content', effective === 'dark' ? '#212121' : '#ffffff');
}

export const themePref = writable<ThemePref>(readStoredPref());

export const effectiveTheme = derived(themePref, ($pref) => resolve($pref));

export function setThemePref(pref: ThemePref) {
	themePref.set(pref);
	if (browser) {
		try {
			localStorage.setItem(LS_KEY, pref);
		} catch {
			/* abaikan */
		}
	}
	applyTheme(resolve(pref));
}

// Terapkan sekali saat modul dimuat + ikuti perubahan sistem bila pref = system.
if (browser) {
	applyTheme(resolve(readStoredPref()));
	try {
		const mq = window.matchMedia('(prefers-color-scheme: dark)');
		mq.addEventListener('change', () => {
			themePref.update((pref) => {
				if (pref === 'system') applyTheme(systemTheme());
				return pref;
			});
		});
	} catch {
		/* matchMedia tidak tersedia — abaikan */
	}
}
