let fold = null;
let picture = null;
let queue = Promise.resolve();

async function handle(data) {
    if (data.kind === "start") {
        const { Fold } = await import(`./fold.js${location.search}`);
        fold = await Fold.start(data.module, { gpu: false });
    } else if (data.kind === "load") {
        picture?.unload();
        picture = fold.load(data.source);
        picture.resize(data.width);
        picture.zoom(data.view);
        picture.band(data.top, data.rows);
        for (const [name, value] of data.values) picture.set(name, value);
    } else if (data.kind === "unload") {
        picture?.unload();
        picture = null;
    } else if (data.kind === "set") {
        picture?.set(data.name, data.value);
    } else if (data.kind === "zoom") {
        picture?.zoom(data.view);
    } else if (data.kind === "frame") {
        const bytes = picture.changes(data.time);
        postMessage({ version: data.version, bytes }, [bytes.buffer]);
    }
}

onmessage = ({ data }) => {
    queue = queue.then(() => handle(data)).catch((error) => console.error(error));
};
