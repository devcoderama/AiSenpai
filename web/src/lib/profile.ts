// Personalisasi (Pengaturan > Personalisasi) — disimpan lokal di browser.
// "Nama yang dipilih" dipakai sebagai sapaan di chat baru.
import { browser } from '$app/environment';

export interface Profile {
	name: string;
	nickname: string;
	job: string;
	about: string;
}

const LS_KEY = 'aisenpai-profile';

export const EMPTY_PROFILE: Profile = { name: '', nickname: '', job: '', about: '' };

export function getProfile(): Profile {
	if (!browser) return { ...EMPTY_PROFILE };
	try {
		const raw = localStorage.getItem(LS_KEY);
		if (!raw) return { ...EMPTY_PROFILE };
		const parsed = JSON.parse(raw) as Partial<Profile>;
		return {
			name: typeof parsed.name === 'string' ? parsed.name : '',
			nickname: typeof parsed.nickname === 'string' ? parsed.nickname : '',
			job: typeof parsed.job === 'string' ? parsed.job : '',
			about: typeof parsed.about === 'string' ? parsed.about : ''
		};
	} catch {
		return { ...EMPTY_PROFILE };
	}
}

export function saveProfile(p: Profile) {
	if (!browser) return;
	try {
		localStorage.setItem(LS_KEY, JSON.stringify(p));
	} catch {
		/* abaikan */
	}
}
