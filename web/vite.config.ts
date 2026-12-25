import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { svelteTesting } from '@testing-library/svelte/vite';
import tailwindcss from '@tailwindcss/vite';

const CONSOLE_DEV_TARGET = process.env.CONSOLE_DEV_TARGET ?? 'http://127.0.0.1:8001';

export default defineConfig({
  plugins: [svelte(), tailwindcss(), ...(process.env.VITEST ? [svelteTesting()] : [])],
  server: {
    proxy: {
      '/api': {
        target: CONSOLE_DEV_TARGET,
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
  test: {
    environment: 'node',
    include: ['src/**/*.test.ts'],
  },
});
