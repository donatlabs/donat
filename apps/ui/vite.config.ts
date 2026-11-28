import path from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { '@': path.resolve(__dirname, 'src') },
    // `@refinest/react` and `@refinest/ui-shadcn` declare react as a peer.
    // If an install ever leaves a nested copy, their hooks run against a
    // different React instance than the one that rendered them ("Invalid
    // hook call"). Forcing one resolution is React's own monorepo advice.
    dedupe: ['react', 'react-dom'],
  },
  // `npm run dev` in front of a running engine. The panel and the engine have
  // to share one origin: the session cookie the engine sets when somebody
  // signs in is only ever sent back to the origin that set it.
  //
  //   DONAT_UPSTREAM=http://localhost:8080 npm run dev
  //
  // Three prefixes are the engine's and go to it: `/v1` (GraphQL, and its
  // subscriptions over a WebSocket), `/auth` (the login's JSON routes and
  // `/auth/session`) and `/sso` (where single sign-on starts and where the
  // provider sends the browser back). Everything else is the panel's own
  // route — `/login`, `/signup`, `/invitation/<id>` included. The container
  // build proxies the same three in nginx (nginx.conf.template).
  server: {
    port: 5174,
    proxy: {
      ...(process.env.DONAT_UPSTREAM
        ? {
            '/auth': { target: process.env.DONAT_UPSTREAM, changeOrigin: false },
            '/sso': { target: process.env.DONAT_UPSTREAM, changeOrigin: false },
            '/v1': { target: process.env.DONAT_UPSTREAM, changeOrigin: false, ws: true },
          }
        : {}),
    },
  },
});
