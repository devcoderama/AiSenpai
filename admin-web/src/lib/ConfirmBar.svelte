<script lang="ts">
	// Bar konfirmasi inline — dipakai sebelum aksi yang mengubah data
	// (mis. ubah role). Tombol tetap dalam SATU baris rata tengah.
	interface Props {
		message: string;
		confirmLabel?: string;
		onconfirm: () => void;
		oncancel: () => void;
	}

	let { message, confirmLabel = 'Ya, lanjutkan', onconfirm, oncancel }: Props = $props();
</script>

<div class="confirm-bar">
	<p>{message}</p>
	<div class="actions">
		<button class="btn" onclick={onconfirm}>{confirmLabel}</button>
		<button class="btn btn-ghost" onclick={oncancel}>Batal</button>
	</div>
</div>
