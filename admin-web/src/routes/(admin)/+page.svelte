<script lang="ts">
	import { fetchUsage, formatRupiah, HttpError, type AdminUsage } from '$lib/api';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	let data = $state<AdminUsage | null>(null);
	let loading = $state(true);
	let error = $state('');

	// Toggle tampil/sembunyi section (ala Tokopay), tersimpan lokal, reversible.
	let showPerRole = $state(true);
	let showPembayaran = $state(true);

	onMount(() => {
		try {
			showPerRole = localStorage.getItem('admin_show_perrole') !== 'off';
			showPembayaran = localStorage.getItem('admin_show_pembayaran') !== 'off';
		} catch {
			// abaikan
		}
		muat();
	});

	async function muat() {
		loading = true;
		error = '';
		try {
			data = await fetchUsage();
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat ringkasan.';
		} finally {
			loading = false;
		}
	}

	function setPerRole(v: boolean) {
		showPerRole = v;
		try {
			localStorage.setItem('admin_show_perrole', v ? 'on' : 'off');
		} catch {
			// abaikan
		}
	}

	function setPembayaran(v: boolean) {
		showPembayaran = v;
		try {
			localStorage.setItem('admin_show_pembayaran', v ? 'on' : 'off');
		} catch {
			// abaikan
		}
	}
</script>

<h1>Ringkasan</h1>
<p class="muted">Minggu berjalan (mulai Senin, UTC){data ? ` — ${data.week_start}` : ''}</p>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={muat}>Coba lagi</button></div>
{:else if data}
	<div class="stats">
		<div class="stat">
			<div class="num">{data.summary.total_users}</div>
			<div class="label">Total user</div>
		</div>
		<div class="stat">
			<div class="num">{data.summary.active_subscriptions}</div>
			<div class="label">Subscription VIP aktif</div>
		</div>
		<div class="stat">
			<div class="num">{data.summary.payments_paid_count}</div>
			<div class="label">Payment lunas minggu ini</div>
		</div>
		<div class="stat">
			<div class="num">{formatRupiah(data.summary.payments_paid_total_idr)}</div>
			<div class="label">Total lunas minggu ini</div>
		</div>
	</div>

	<div class="card">
		<Toggle label="Pemakaian per role" checked={showPerRole} onchange={setPerRole} />
		{#if showPerRole}
			<div class="table-wrap">
				<table>
					<thead>
						<tr><th>Role</th><th>User</th><th>Token minggu ini</th></tr>
					</thead>
					<tbody>
						{#each data.by_role as row}
							<tr>
								<td><span class="badge badge-{row.role}">{row.role}</span></td>
								<td>{row.users}</td>
								<td>{row.total_tokens.toLocaleString('id-ID')}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
			<p class="muted">Token adalah estimasi, bukan hitungan resmi upstream.</p>
		{/if}
	</div>

	<div class="card">
		<Toggle label="Ringkasan pembayaran" checked={showPembayaran} onchange={setPembayaran} />
		{#if showPembayaran}
			<p>
				Payment lunas minggu ini: <strong>{data.summary.payments_paid_count}</strong> —
				total <strong>{formatRupiah(data.summary.payments_paid_total_idr)}</strong>.
			</p>
			<div class="actions">
				<a class="btn" href="/pembayaran">Lihat pembayaran</a>
				<a class="btn" href="/pengguna">Lihat pengguna</a>
			</div>
		{/if}
	</div>
{/if}
