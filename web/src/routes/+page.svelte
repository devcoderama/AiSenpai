<script lang="ts">
	import { goto } from '$app/navigation';
	import { isLoggedIn } from '$lib/api';

	function mulaiChat() {
		// Tamu bisa langsung chat — tanpa login, max 5 conversation baru / 30 menit.
		goto('/chat');
	}
</script>

<svelte:head>
	<title>AiSenpai — Chat AI Muse Spark</title>
</svelte:head>

<div class="container">
	<section class="hero">
		<h1>Ngobrol dengan <span class="accent">Muse Spark</span>, tanpa ribet.</h1>
		<p class="lead">
			AiSenpai adalah chat AI berbasis Muse Spark. Gratis untuk mulai — daftar dengan Google,
			GitHub, atau email. Tanpa password, tanpa kartu kredit.
		</p>
		<div class="actions">
			<button class="btn" onclick={mulaiChat}>Coba sebagai tamu</button>
			{#if isLoggedIn()}
				<a class="btn btn-ghost" href="/chat">Lanjut ke Chat →</a>
			{:else}
				<a class="btn btn-ghost" href="/masuk">Masuk / Daftar</a>
			{/if}
		</div>
		<p class="small muted">Tamu: 5 chat baru per 30 menit. Login untuk history tersimpan di semua perangkat.</p>
	</section>

	<section class="features">
		<div class="card">
			<h3>⚡ Cepat</h3>
			<p>Jawaban mengalir (streaming) langsung saat model mengetik — tidak perlu menunggu selesai.</p>
		</div>
		<div class="card">
			<h3>🔒 Privasi dulu</h3>
			<p>Login tanpa password (Google, GitHub, atau kode OTP email). Key upstream tidak pernah menyentuh browser kamu.</p>
		</div>
		<div class="card">
			<h3>💎 VIP Rp25.000/bulan</h3>
			<p>Limit 500 juta token/minggu, tanpa batas panjang pesan. Bayar via QRIS, DANA, GoPay, VA, atau retail.</p>
		</div>
		<div class="card">
			<h3>🔑 API untuk agen</h3>
			<p>Key <code>sk-aisenpai-...</code> yang kompatibel dengan OpenAI — pakai di Hermes atau agen lain lewat <code>/v1/chat/completions</code>.</p>
		</div>
	</section>

	<section class="card pricing-teaser">
		<h2>Paket</h2>
		<div class="plans">
			<div class="plan">
				<h3>Free</h3>
				<p class="price">Rp0</p>
				<ul>
					<li>50 juta token/minggu</li>
					<li>Max 4.000 karakter/pesan</li>
					<li>Max 50 pesan/conversation</li>
				</ul>
			</div>
			<div class="plan vip">
				<h3>VIP <span class="badge vip">Populer</span></h3>
				<p class="price"><s class="muted">Rp50.000</s> Rp25.000 <span class="small muted">/ 30 hari</span></p>
				<ul>
					<li>500 juta token/minggu</li>
					<li>Tanpa batas panjang pesan</li>
					<li>Tanpa batas pesan/conversation</li>
				</ul>
				<a class="btn" href="/premium">Upgrade VIP</a>
			</div>
		</div>
		<p class="small muted">Token di sini adalah estimasi dari jumlah karakter — bukan hitungan resmi upstream.</p>
	</section>
</div>

<style>
	.hero {
		text-align: center;
		padding: 3rem 0 2rem;
	}
	.hero h1 {
		font-size: 2.4rem;
		line-height: 1.2;
		margin: 0 0 1rem;
	}
	.hero .accent {
		color: var(--accent-2);
	}
	.lead {
		font-size: 1.15rem;
		color: var(--muted);
		max-width: 640px;
		margin: 0 auto 1.5rem;
	}
	.actions {
		display: flex;
		gap: 0.75rem;
		justify-content: center;
		flex-wrap: wrap;
	}
	.features {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
		gap: 1rem;
		margin: 2rem 0;
	}
	.features h3 {
		margin-top: 0;
	}
	.pricing-teaser h2 {
		margin-top: 0;
	}
	.plans {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
		gap: 1rem;
		margin: 1rem 0;
	}
	.plan {
		border: 1px solid var(--border);
		border-radius: var(--radius);
		padding: 1rem;
	}
	.plan.vip {
		border-color: #8a6d00;
		background: #1d1807;
	}
	.price {
		font-size: 1.4rem;
		font-weight: 700;
	}
	.plan ul {
		padding-left: 1.2rem;
		color: var(--muted);
	}
	@media (max-width: 640px) {
		.hero h1 {
			font-size: 1.8rem;
		}
	}
</style>
