// Opsi lanjutan tampilan (Pengaturan > Tampilan > Tingkat lanjut):
// pilihan font + warna latar/depan kustom (hex), disimpan di localStorage.
import { browser } from '$app/environment';
import { writable } from 'svelte/store';

export type FontChoice = 'sans' | 'serif' | 'mono';

const LS_FONT = 'aisenpai-font';
const LS_BG = 'aisenpai-color-bg';
const LS_FG = 'aisenpai-color-fg';

function lsGet(key: string): string | null {
	if (!browser) return null;
	try {
		return localStorage.getItem(key);
	} catch {
		return null;
	}
}
function lsSet(key: string, value: string) {
	if (!browser) return;
	try {
		localStorage.setItem(key, value);
	} catch {
		/* abaikan */
	}
}
function lsDel(key: string) {
	if (!browser) return;
	try {
		localStorage.removeItem(key);
	} catch {
		/* abaikan */
	}
}

function readFont(): FontChoice {
	const raw = lsGet(LS_FONT);
	return raw === 'serif' || raw === 'mono' ? raw : 'sans';
}

function applyFont(f: FontChoice) {
	if (!browser) return;
	document.documentElement.setAttribute('data-font', f);
}

export const fontChoice = writable<FontChoice>(readFont());

export function setFont(f: FontChoice) {
	fontChoice.set(f);
	lsSet(LS_FONT, f);
	applyFont(f);
}

export function getCustomColors(): { bg: string | null; fg: string | null } {
	return { bg: lsGet(LS_BG), fg: lsGet(LS_FG) };
}

export function setCustomColor(kind: 'bg' | 'fg', hex: string | null) {
	const key = kind === 'bg' ? LS_BG : LS_FG;
	if (hex) lsSet(key, hex);
	else lsDel(key);
	applyCustomColors();
}

export function resetCustomColors() {
	lsDel(LS_BG);
	lsDel(LS_FG);
	applyCustomColors();
}

/** Terapkan warna kustom sebagai override variabel CSS (inline style menang). */
export function applyCustomColors() {
	if (!browser) return;
	const { bg, fg } = getCustomColors();
	const el = document.documentElement;
	if (bg) {
		el.style.setProperty('--bg', bg);
		el.style.setProperty('--sidebar-bg', bg);
	} else {
		el.style.removeProperty('--bg');
		el.style.removeProperty('--sidebar-bg');
	}
	if (fg) el.style.setProperty('--text', fg);
	else el.style.removeProperty('--text');
}

export function isValidHex(hex: string): boolean {
	return /^#[0-9a-fA-F]{6}$/.test(hex.trim());
}

if (browser) {
	applyFont(readFont());
	applyCustomColors();
}
