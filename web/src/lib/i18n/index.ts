// i18n AiSenpai — ringan, tanpa library: Svelte store + kamus.
// Bahasa disimpan di localStorage key "aisenpai-lang" sebagai preferensi:
// "auto" (deteksi dari navigator.language: id -> Indonesia, lainnya English),
// "id", atau "en". Struktur kamus gampang ditambah bahasa lain:
// tambah file xx.ts (tipe Dict) lalu daftarkan di sini.
import { browser } from '$app/environment';
import { derived, get, writable, type Readable } from 'svelte/store';
import { en } from './en';
import { id, type Dict } from './id';

export type { Dict };
export type LangPref = 'auto' | 'id' | 'en';
export type Lang = 'id' | 'en';

const LS_KEY = 'aisenpai-lang';

export const LANG_OPTIONS: { value: LangPref; label: string }[] = [
	{ value: 'auto', label: 'auto' }, // label diganti komponen (butuh dict)
	{ value: 'id', label: 'Bahasa Indonesia' },
	{ value: 'en', label: 'English' }
];

function detect(): Lang {
	if (!browser) return 'id';
	try {
		return navigator.language.toLowerCase().startsWith('id') ? 'id' : 'en';
	} catch {
		return 'id';
	}
}

function readStoredPref(): LangPref {
	if (!browser) return 'auto';
	try {
		const raw = localStorage.getItem(LS_KEY);
		if (raw === 'id' || raw === 'en' || raw === 'auto') return raw;
	} catch {
		/* abaikan */
	}
	return 'auto';
}

function resolve(pref: LangPref): Lang {
	return pref === 'auto' ? detect() : pref;
}

export const langPref = writable<LangPref>(readStoredPref());

export const lang: Readable<Lang> = derived(langPref, ($pref) => resolve($pref));

export const dict: Readable<Dict> = derived(lang, ($lang) => ($lang === 'en' ? en : id));

export function setLangPref(pref: LangPref) {
	langPref.set(pref);
	if (browser) {
		try {
			localStorage.setItem(LS_KEY, pref);
		} catch {
			/* abaikan */
		}
	}
	// <html lang> mengikuti bahasa aktif (aksesibilitas + SEO).
	if (browser) document.documentElement.lang = resolve(pref);
}

/** Kamus aktif untuk pemakaian di luar template (handler dsb.). */
export function t(): Dict {
	return get(dict);
}

export function fmtNum(n: number): string {
	return n.toLocaleString(get(lang) === 'id' ? 'id-ID' : 'en-US');
}

export function fmtDate(d: string | Date): string {
	const date = typeof d === 'string' ? new Date(d) : d;
	return date.toLocaleDateString(get(lang) === 'id' ? 'id-ID' : 'en-US');
}

export function fmtDateTime(d: string | Date): string {
	const date = typeof d === 'string' ? new Date(d) : d;
	return date.toLocaleString(get(lang) === 'id' ? 'id-ID' : 'en-US');
}

if (browser) {
	document.documentElement.lang = resolve(readStoredPref());
}
