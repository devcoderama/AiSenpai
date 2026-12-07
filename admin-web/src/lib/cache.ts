import type { AdminPayment, AdminUser, AuditLog } from './api';

// Cache ringan di sessionStorage supaya halaman detail bisa dibuka
// langsung dari daftar (tanpa endpoint detail per-id di backend).
// Bila cache kosong (mis. buka link langsung), halaman detail mengambil
// daftar terbaru (limit 100) lalu mencari id di dalamnya.

const PREFIX = 'aisenpai_admin_cache_';

function read<T>(key: string): T[] {
	try {
		const raw = sessionStorage.getItem(PREFIX + key);
		return raw ? (JSON.parse(raw) as T[]) : [];
	} catch {
		return [];
	}
}

function write<T>(key: string, items: T[]): void {
	try {
		sessionStorage.setItem(PREFIX + key, JSON.stringify(items));
	} catch {
		// sessionStorage penuh / tidak tersedia — abaikan, halaman detail
		// akan fetch ulang dari API.
	}
}

export const userCache = {
	get: (): AdminUser[] => read<AdminUser>('users'),
	set: (items: AdminUser[]) => write('users', items),
	find: (id: string) => read<AdminUser>('users').find((u) => u.id === id)
};

export const paymentCache = {
	get: (): AdminPayment[] => read<AdminPayment>('payments'),
	set: (items: AdminPayment[]) => write('payments', items),
	find: (id: string) => read<AdminPayment>('payments').find((p) => p.id === id)
};

export const auditCache = {
	get: (): AuditLog[] => read<AuditLog>('audit'),
	set: (items: AuditLog[]) => write('audit', items),
	find: (id: string) => read<AuditLog>('audit').find((a) => a.id === id)
};
