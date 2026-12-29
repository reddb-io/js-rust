function partition3(xs, pred) {
  const result2 = { included: [], excluded: [] };
  for (const x of xs) {
    if (pred(x)) result2.included.push(x);
    else result2.excluded.push(x);
  }
  return result2;
}
class Collector {
  constructor(props) { this.props = props; }
  async *readRepoInBatches(repo, batchSize) {
    let batch = [];
    for (const image of repo.images) {
      batch.push({ digest: image, tags: [image + "-tag", "latest"], size: image.length });
      if (batch.length === batchSize) { yield batch; batch = []; }
    }
    if (batch.length) yield batch;
  }
  async run(repo) {
    const active = new Set(["b-tag"]);
    for await (const batch of this.readRepoInBatches(repo, 2)) {
      await null;
      const { included: isolated, excluded: notIsolated } = partition3(batch, (asset) => !asset.tags.some((t) => active.has(t)));
      console.log(`${isolated.length} isolated images`, `${notIsolated.length} not isolated`, batch.length);
      let deletables = isolated;
      let untaggables = [];
      if (this.props.keep) {
        ({ included: untaggables, excluded: deletables } = partition3(isolated, (img) => img.size > 1));
      }
      console.log(deletables.map((d) => d.digest).join(), untaggables.map((d) => d.digest).join());
    }
  }
}
(async () => {
  await new Collector({ keep: true }).run({ images: ["a", "b", "cc"] });
  await new Collector({}).run({ images: ["a", "b", "cc"] });
})();
