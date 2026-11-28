# Build context is this directory (apps/ui), not the repository root: the
# panel is its own npm project and depends on nothing else in the tree.
FROM node:22-alpine AS build
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY . .
# Vite inlines VITE_* at build time, so the endpoint is baked into the bundle.
# The default is relative on purpose — nginx proxies it to the engine below, so
# the panel and the engine share an origin whatever port the host publishes.
ARG VITE_DONAT_GRAPHQL_URL=/v1/graphql
# Empty: the panel sends no `X-Donat-Role` and acts as whatever the
# token says. Naming one here is for an account holding several roles,
# where the panel should act as a particular one — and it has to be a
# role that account actually holds, or every screen is refused.
ARG VITE_DONAT_ROLE=
# The deployments this build serves; see .env.example.
ARG VITE_DONAT_STANDS=
RUN npm run build

FROM nginx:alpine
# nginx:alpine renders /etc/nginx/templates/*.template with envsubst at start,
# so the engine's address stays a runtime setting rather than a rebuild.
COPY nginx.conf.template /etc/nginx/templates/default.conf.template
COPY --from=build /app/dist /usr/share/nginx/html
