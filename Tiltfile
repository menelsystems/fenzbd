# Local dev loop: `tilt up`, then open the UI link (Vite, hot reload).
#
# - api: fenzbd on 127.0.0.1:8090, config + data in .dev/ (rebuilt on crates/ changes)
# - web: Vite dev server, proxying /api and /fenzbd/v1 to the api and adding its key
#
# Override the api port with FENZBD_DEV_PORT.

port = os.getenv('FENZBD_DEV_PORT', '8090')
api_url = 'http://127.0.0.1:%s' % port
dev_dir = os.path.join(config.main_dir, '.dev')

local_resource(
    'web-deps',
    cmd='pnpm -C web install --frozen-lockfile',
    deps=['web/package.json', 'web/pnpm-lock.yaml'],
    labels=['web'],
)

local_resource(
    'api',
    cmd='cargo build -p fenzbd',
    deps=['crates', 'Cargo.toml', 'Cargo.lock'],
    serve_cmd='cargo run -q -p fenzbd -- -f %s -s 127.0.0.1:%s' % (dev_dir, port),
    readiness_probe=probe(
        period_secs=1,
        http_get=http_get_action(port=int(port), host='127.0.0.1', path='/fenzbd/v1/version'),
    ),
    links=[link(api_url, 'api')],
    labels=['api'],
)

local_resource(
    'web',
    serve_cmd='pnpm dev --host 127.0.0.1 --port 5173 --strictPort',
    serve_dir='web',
    serve_env={
        'VITE_FENZBD_URL': api_url,
        'FENZBD_DEV_INI': os.path.join(dev_dir, 'sabnzbd.ini'),
    },
    resource_deps=['web-deps'],
    links=[link('http://127.0.0.1:5173', 'ui')],
    labels=['web'],
)
