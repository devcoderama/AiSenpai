<script lang="ts">
	import { page } from '$app/stores';
	import {
		addUserCookie,
		changeUserRole,
		fetchCookies,
		fetchUserCookies,
		fetchUsers,
		formatDate,
		HttpError,
		removeUserCookie,
		type AdminUser,
		type CookieAssignment,
		type UpstreamCookie
	} from '$lib/api';
	import { userCache } from '$lib/cache';
	import { dict, fmtNum, t } from '$lib/i18n';
	import ConfirmBar from '$lib/ConfirmBar.svelte';
	import { onMount } from 'svelte';

	let user = $state<AdminUser | null>(null);
	let loading = $state(true);
	let error = $state('');
	let info = $state('');
	let pendingRole = $state<'admin' | 'vip' | 'free' | null>(null);
	let saving = $state(false);

	// Cookie upstream (Modul 10): set tetap per user — VIP 5 slot, free 1 slot.
	let assignments = $state<CookieAssignment[]>([]);
	let healthyCookies = $state<UpstreamCookie[]>([]);
	let cookieError = $state('');
	let cookieInfo = $state('');
	let cookieSaving = $state(false);
	let newCookieId = $state('');
	let newSlot = $state(1);
	let pendingRemove = $state<string | null>(null);

	const id = $page.params.id ?? '';

	onMount(async () => {
		const cached = userCache.find(id);
		if (cached) {
			user = cached;
			loading = false;
			await muatCookie();
			return;
		}
		try {
			const res = await fetchUsers({ limit: 100, offset: 0 });
			userCache.set(res.users);
			user = res.users.find((u) => u.id === id) ?? null;
			if (!user) error = t().users.notFound;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().users.loadDetailError;
		} finally {
			loading = false;
		}
		if (user) await muatCookie();
	});

	async function muatCookie() {
		cookieError = '';
		try {
			const [res, all] = await Promise.all([fetchUserCookies(id), fetchCookies()]);
			assignments = res.assignments;
			healthyCookies = all.cookies.filter((c) => c.status === 'active' && !c.is_guest);
			if (healthyCookies.length > 0 && !newCookieId) newCookieId = healthyCookies[0].id;
		} catch (e) {
			cookieError = e instanceof HttpError ? e.message : t().users.loadCookiesError;
		}
	}

	async function tambahAssignment() {
		if (!newCookieId) {
			cookieError = t().users.noHealthy;
			return;
		}
		cookieSaving = true;
		cookieError = '';
		cookieInfo = '';
		try {
			await addUserCookie(id, { cookie_id: newCookieId, slot: newSlot });
			cookieInfo = t().users.assignedAdded(newSlot);
			await muatCookie();
		} catch (e) {
			cookieError = e instanceof HttpError ? e.message : t().users.addError;
		} finally {
			cookieSaving = false;
		}
	}

	async function lepasAssignment(cookieId: string) {
		pendingRemove = null;
		cookieSaving = true;
		cookieError = '';
		cookieInfo = '';
		try {
			await removeUserCookie(id, cookieId);
			cookieInfo = t().users.removed;
			await muatCookie();
		} catch (e) {
			cookieError = e instanceof HttpError ? e.message : t().users.removeError;
		} finally {
			cookieSaving = false;
		}
	}

	async function ubahRole() {
		if (!user || !pendingRole) return;
		const target = pendingRole;
		pendingRole = null;
		saving = true;
		error = '';
		info = '';
		try {
			const res = await changeUserRole(user.id, target);
			user = { ...user, role: res.role };
			info = t().users.roleChanged(res.email, res.old_role, res.role);
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().users.changeError;
		} finally {
			saving = false;
		}
	}
</script>

<div class="actions" style="justify-content: flex-start;">
	<a class="btn btn-ghost" href="/pengguna">{$dict.users.backToList}</a>
</div>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error && !user}
	<div class="error">{error}</div>
{:else if user}
	<h1>{user.email}</h1>
	<div class="card">
		<dl class="kv">
			<dt>{$dict.users.roleLabel}</dt>
			<dd><span class="badge badge-{user.role}">{user.role}</span></dd>
			<dt>{$dict.users.tokensLabel}</dt>
			<dd>{fmtNum(user.tokens_this_week)} {$dict.users.tokensNote}</dd>
			<dt>{$dict.users.statusLabel}</dt>
			<dd>{user.is_banned ? $dict.users.statusBanned : $dict.users.statusActive}</dd>
			<dt>{$dict.users.registered}</dt>
			<dd>{formatDate(user.created_at)}</dd>
			<dt>{$dict.users.idLabel}</dt>
			<dd>{user.id}</dd>
		</dl>
	</div>

	{#if error}
		<div class="error">{error}</div>
	{/if}
	{#if info}
		<div class="success">{info}</div>
	{/if}

	<div class="card">
		<h2>{$dict.users.changeRole}</h2>
		<p class="muted">
			{$dict.users.changeRoleHint}
		</p>
		{#if pendingRole}
			<ConfirmBar
				message={$dict.users.confirmRole(user.email, pendingRole)}
				confirmLabel={$dict.users.confirmYes}
				onconfirm={ubahRole}
				oncancel={() => (pendingRole = null)}
			/>
		{:else}
			<div class="actions">
				<button
					class="danger"
					disabled={saving || user.role === 'admin'}
					onclick={() => (pendingRole = 'admin')}>{$dict.users.makeAdmin}</button
				>
				<button
					class="warn"
					disabled={saving || user.role === 'vip'}
					onclick={() => (pendingRole = 'vip')}>{$dict.users.makeVip}</button
				>
				<button
					disabled={saving || user.role === 'free'}
					onclick={() => (pendingRole = 'free')}>{$dict.users.makeFree}</button
				>
			</div>
		{/if}
	</div>

	<div class="card">
		<h2>{$dict.users.cookiesTitle}</h2>
		<p class="muted">
			{$dict.users.cookiesHint}
		</p>
		<details class="muted">
			<summary>{$dict.common.moreDetails}</summary>
			<p class="muted">{$dict.users.cookiesDetails}</p>
		</details>
		{#if cookieError}
			<div class="error">{cookieError}</div>
		{/if}
		{#if cookieInfo}
			<div class="success">{cookieInfo}</div>
		{/if}
		{#if pendingRemove}
			<ConfirmBar
				message={$dict.users.confirmRemove}
				confirmLabel={$dict.users.confirmRemoveYes}
				onconfirm={() => lepasAssignment(pendingRemove as string)}
				oncancel={() => (pendingRemove = null)}
			/>
		{/if}
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.users.colSlot}</th>
						<th>{$dict.users.colCookie}</th>
						<th>{$dict.users.colStatus}</th>
						<th>{$dict.users.colAssigned}</th>
						<th></th>
					</tr>
				</thead>
				<tbody>
					{#each assignments as a}
						<tr>
							<td>{a.slot}</td>
							<td>
								<a href="/cookie/{a.cookie_id}">{a.label}</a>
								<br /><span class="muted" style="font-size: 0.8rem;">{a.cookie_names.join(', ')}</span>
							</td>
							<td><span class="badge badge-{a.status}">{a.status}</span></td>
							<td>{formatDate(a.assigned_at)}</td>
							<td>
								<button
									disabled={cookieSaving}
									onclick={() => (pendingRemove = a.cookie_id)}>{$dict.users.removeBtn}</button
								>
							</td>
						</tr>
					{/each}
					{#if assignments.length === 0}
						<tr><td colspan="5" class="muted">{$dict.users.emptyAssign}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div style="margin-top: 0.75rem;">
			<label for="new-cookie">{$dict.users.addManual}</label>
			<div style="display: flex; gap: 0.5rem; flex-wrap: wrap;">
				<select id="new-cookie" bind:value={newCookieId} style="flex: 1; min-width: 12rem;">
					{#each healthyCookies as c}
						<option value={c.id}>{c.label} ({c.cookie_names.join(', ')})</option>
					{/each}
					{#if healthyCookies.length === 0}
						<option value="">{$dict.users.noHealthyOption}</option>
					{/if}
				</select>
				<label for="new-slot" style="align-self: center;">{$dict.users.slotLabel}</label>
				<input
					id="new-slot"
					type="number"
					min="1"
					max="5"
					bind:value={newSlot}
					style="width: 4.5rem;"
				/>
				<button
					class="btn"
					disabled={cookieSaving || healthyCookies.length === 0}
					onclick={tambahAssignment}
				>
					{cookieSaving ? $dict.common.saving : $dict.users.addBtn}
				</button>
			</div>
		</div>
	</div>
{/if}
