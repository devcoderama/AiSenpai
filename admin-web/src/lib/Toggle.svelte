<script lang="ts">
	// Toggle geser ala halaman channel Tokopay: ON = tampil, OFF = sembunyi.
	// Reversible — pengguna bisa menghidupkan lagi kapan saja.
	interface Props {
		label: string;
		checked: boolean;
		onchange: (value: boolean) => void;
	}

	let { label, checked, onchange }: Props = $props();
</script>

<div class="toggle-row">
	<span>{label}</span>
	<label class="switch" title="{label}: {checked ? 'tampil' : 'sembunyi'}">
		<input type="checkbox" {checked} onchange={(e) => onchange(e.currentTarget.checked)} />
		<span class="slider"></span>
	</label>
</div>
