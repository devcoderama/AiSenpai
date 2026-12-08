// Opsi tampilan (Pengaturan > Tampilan): pilihan font, aksen, + warna
// latar/depan kustom (hex), disimpan di localStorage.
// Aksen mengubah --link (tautan, outline, penanda terpilih) — BUKAN
// --accent (tombol utama hitam/putih ala ChatGPT tetap).
// Warna kustom juga menimpa token kaca (--glass-*) supaya permukaan
// translusen tetap selaras dengan latar, bukan bentrok dengan token lama.
import { browser } from '$app/environment';
import { writable } from 'svelte/store';

export type FontChoice = 'sans' | 'serif' | 'mono';

/** Aksen: 'default' = biru bawaan (#2563eb light / #8ab4f8 dark). */
export type AccentChoice = 'default' | 'green' | 'purple' | 'orange' | 'pink';

/** Pasangan warna aksen per tema — dipilih supaya kontras teks tetap
   aman: terang >= ~4.5:1 di atas #fcfcfc, gelap terang di atas #212121. */
export const ACCENT_COLORS: Record<AccentChoice, { light: string; dark: string }> = {
	default: { light: '#2563eb', dark: '#8ab4f8' },
	green: { light: '#15803d', dark: '#4ade80' },
	purple: { light: '#6d28d9', dark: '#c084fc' },
	orange: { light: '#c2410c', dark: '#fb923c' },
	pink: { light: '#be185d', dark: '#f472b6' }
};

export const ACCENT_CHOICES: AccentChoice[] = ['default', 'green', 'purple', 'orange', 'pink'];

const LS_FONT = 'aisenpai-font';
const LS_BG = 'aisenpai-color-bg';
const LS_FG = 'aisenpai-color-fg';
const LS_ACCENT = 'aisenpai-accent';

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

function readAccent(): AccentChoice {
	const raw = lsGet(LS_ACCENT);
	return raw === 'green' || raw === 'purple' || raw === 'orange' || raw === 'pink'
		? raw
		: 'default';
}

function effectiveTheme(): 'light' | 'dark' {
	if (!browser) return 'light';
	return document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
}

/** Terapkan aksen: default = hapus override (CSS tema yang mengatur
   --link); pilihan lain = set --link sesuai tema aktif. */
export function applyAccent(choice: AccentChoice = readAccent()) {
	if (!browser) return;
	const el = document.documentElement;
	if (choice === 'default') {
		el.style.removeProperty('--link');
	} else {
		el.style.setProperty('--link', ACCENT_COLORS[choice][effectiveTheme()]);
	}
}

export const accentChoice = writable<AccentChoice>(readAccent());

export function setAccent(c: AccentChoice) {
	accentChoice.set(c);
	lsSet(LS_ACCENT, c);
	applyAccent(c);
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

function hexToRgb(hex: string): [number, number, number] | null {
	const m = /^#([0-9a-fA-F]{6})$/.exec(hex.trim());
	if (!m) return null;
	const n = parseInt(m[1], 16);
	return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function rgba(hex: string, alpha: number): string | null {
	const rgb = hexToRgb(hex);
	return rgb ? `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${alpha})` : null;
}

/** Terapkan warna kustom sebagai override variabel CSS (inline style menang).
   Selain --bg/--text, token kaca ikut diturunkan dari warna yang sama
   (permukaan kaca = warna latar dengan alpha) supaya kaca tidak bentrok
   dengan latar kustom; --ambient ikut tint warna depan. Tanpa warna kustom,
   semua override dicabut dan token CSS bawaan yang berlaku. */
export function applyCustomColors() {
	if (!browser) return;
	const { bg, fg } = getCustomColors();
	const el = document.documentElement;
	const glassVars: Array<[string, string | null]> = bg
		? [
				['--glass-bg', rgba(bg, 0.72)],
				['--glass-bg-strong', rgba(bg, 0.88)],
				['--glass-bg-subtle', rgba(bg, 0.55)],
				['--glass-sidebar', rgba(bg, 0.78)],
				['--glass-composer', rgba(bg, 0.82)]
			]
		: [
				['--glass-bg', null],
				['--glass-bg-strong', null],
				['--glass-bg-subtle', null],
				['--glass-sidebar', null],
				['--glass-composer', null]
			];
	if (bg) {
		el.style.setProperty('--bg', bg);
		el.style.setProperty('--sidebar-bg', bg);
	} else {
		el.style.removeProperty('--bg');
		el.style.removeProperty('--sidebar-bg');
	}
	for (const [name, value] of glassVars) {
		if (value) el.style.setProperty(name, value);
		else el.style.removeProperty(name);
	}
	if (fg) {
		el.style.setProperty('--text', fg);
		const border = rgba(fg, 0.09);
		const borderDark = rgba(fg, 0.08);
		if (border) el.style.setProperty('--glass-border', border);
		if (borderDark) el.style.setProperty('--glass-border-dark', borderDark);
		const ambient = `radial-gradient(1100px 520px at 85% -10%, ${rgba(fg, 0.035)}, transparent 60%), radial-gradient(900px 480px at -10% 110%, ${rgba(fg, 0.03)}, transparent 60%)`;
		el.style.setProperty('--ambient', ambient);
	} else {
		el.style.removeProperty('--text');
		el.style.removeProperty('--glass-border');
		el.style.removeProperty('--glass-border-dark');
		el.style.removeProperty('--ambient');
	}
}

export function isValidHex(hex: string): boolean {
	return /^#[0-9a-fA-F]{6}$/.test(hex.trim());
}

if (browser) {
	applyFont(readFont());
	applyCustomColors();
	applyAccent(readAccent());
	// Tema bisa berubah dari mana saja (theme.ts) — aksen mengikuti tema
	// aktif tanpa perlu menyentuh theme.ts.
	try {
		new MutationObserver((mutations) => {
			for (const m of mutations) {
				if (m.type === 'attributes' && m.attributeName === 'data-theme') applyAccent();
			}
		}).observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
	} catch {
		/* abaikan */
	}
}
