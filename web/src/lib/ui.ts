// State UI global: modal login ala ChatGPT (overlay, bisa dibuka dari mana saja).
import { writable } from 'svelte/store';

/** true = modal login tampil. */
export const loginModalOpen = writable(false);

/** Pesan error OAuth yang diteruskan lewat /masuk?oauth=... */
export const loginError = writable('');

export function openLoginModal() {
	loginModalOpen.set(true);
}

export function closeLoginModal() {
	loginModalOpen.set(false);
	loginError.set('');
}
