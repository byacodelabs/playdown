<script lang="ts">
  import { ICONS, type IconName } from "./icons";
  let { name, size = 24 }: { name: IconName; size?: number } = $props();
</script>

<svg class="md-ico" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" fill="currentColor"><path d={ICONS[name]} /></svg>
