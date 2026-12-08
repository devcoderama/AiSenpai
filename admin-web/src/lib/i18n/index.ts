// i18n dashboard admin — ringan, tanpa library: Svelte store + kamus.
// Pola sama seperti web client: bahasa disimpan di localStorage key
// "aisenpai-lang" sebagai preferensi: "auto" (deteksi dari
// navigator.language: id -> Indonesia, ja/ko/zh/es -> bahasa itu,
// lainnya English), atau salah satu dari id/en/ja/ko/zh/es.
import { browser } from '$app/environment';
import { derived, get, writable, type Readable } from 'svelte/store';
import { en } from './en';
import { es } from './es';
import { id, type Dict } from './id';
import { ja } from './ja';
import { ko } from './ko';
import { zh } from './zh';

export type { Dict };
export type LangPref = 'auto' | 'id' | 'en' | 'ja' | 'ko' | 'zh' | 'es';
export type Lang = 'id' | 'en' | 'ja' | 'ko' | 'zh' | 'es';

const LS_KEY = 'aisenpai-lang';

export const LANG_OPTIONS: { value: LangPref; label: string }[] = [
	{ value: 'auto', label: 'auto' }, // label diganti komponen (butuh dict)
	{ value: 'id', label: 'Bahasa Indonesia' },
	{ value: 'en', label: 'English' },
	{ value: 'ja', label: '日本語' },
	{ value: 'ko', label: '한국어' },
	{ value: 'zh', label: '简体中文' },
	{ value: 'es', label: 'Español' }
];

const DICTS: Record<Lang, Dict> = { id, en, ja, ko, zh, es };

const LOCALES: Record<Lang, string> = {
	id: 'id-ID',
	en: 'en-US',
	ja: 'ja-JP',
	ko: 'ko-KR',
	zh: 'zh-CN',
	es: 'es-ES'
};

function detect(): Lang {
	if (!browser) return 'id';
	try {
		const tag = navigator.language.toLowerCase();
		if (tag.startsWith('id')) return 'id';
		if (tag.startsWith('ja')) return 'ja';
		if (tag.startsWith('ko')) return 'ko';
		if (tag.startsWith('zh')) return 'zh';
		if (tag.startsWith('es')) return 'es';
		return 'en';
	} catch {
		return 'id';
	}
}

function readStoredPref(): LangPref {
	if (!browser) return 'auto';
	try {
		const raw = localStorage.getItem(LS_KEY);
		if (
			raw === 'id' ||
			raw === 'en' ||
			raw === 'ja' ||
			raw === 'ko' ||
			raw === 'zh' ||
			raw === 'es' ||
			raw === 'auto'
		)
			return raw;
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

export const dict: Readable<Dict> = derived(lang, ($lang) => DICTS[$lang]);

export function setLangPref(pref: LangPref) {
	langPref.set(pref);
	if (browser) {
		try {
			localStorage.setItem(LS_KEY, pref);
		} catch {
			/* abaikan */
		}
	}
	// <html lang> mengikuti bahasa aktif (aksesibilitas).
	if (browser) document.documentElement.lang = resolve(pref);
}

/** Kamus aktif untuk pemakaian di luar template (handler dsb.). */
export function t(): Dict {
	return get(dict);
}

export function fmtNum(n: number): string {
	return n.toLocaleString(LOCALES[get(lang)]);
}

export function fmtDate(d: string | Date): string {
	const date = typeof d === 'string' ? new Date(d) : d;
	return date.toLocaleDateString(LOCALES[get(lang)]);
}

export function fmtDateTime(d: string | Date): string {
	const date = typeof d === 'string' ? new Date(d) : d;
	return date.toLocaleString(LOCALES[get(lang)]);
}

if (browser) {
	document.documentElement.lang = resolve(readStoredPref());
}
