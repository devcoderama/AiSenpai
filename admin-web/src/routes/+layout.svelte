<script lang="ts">
	// Init tema + bahasa (side-effect import: terapkan preferensi tersimpan).
	import '../app.css';
	import '$lib/i18n';
	import '$lib/theme';

	let { children } = $props();
</script>

{@render children()}
