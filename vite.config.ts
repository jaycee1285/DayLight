import { sveltekit } from '@sveltejs/kit/vite';
import { defaultClientConditions, defineConfig } from 'vite';
import Icons from 'unplugin-icons/vite';

export default defineConfig({
	// vite-plugin-svelte v4 adds its condition but drops Vite 6's browser
	// defaults. Keep them so client lifecycle imports never resolve to SSR code.
	resolve: { conditions: [...defaultClientConditions] },
	plugins: [
		sveltekit(),
		Icons({
			compiler: 'svelte',
			autoInstall: false
		})
	],

	// Tauri expects a fixed port
	server: {
		host: '127.0.0.1',
		port: 43181,
		strictPort: true,
		watch: {
			ignored: ['**/src-tauri/**']
		}
	},

	// Clear the screen in dev mode
	clearScreen: false,

	// Env prefix for Tauri
	envPrefix: ['VITE_', 'TAURI_']
});
