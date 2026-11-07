import { defineConfig } from 'astro/config';

export default defineConfig({
  site: 'https://openfader.example.com',
  outDir: './dist',
  trailingSlash: 'never',
  vite: {
    server: {
      allowedHosts: ['localhost', '127.0.0.1'],
    },
    preview: {
      allowedHosts: ['localhost', '127.0.0.1'],
    },
  },
});
