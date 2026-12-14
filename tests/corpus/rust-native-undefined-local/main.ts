interface Reading { ease?: number }
class Reader {
  getScore(): Reading {
    const ease = undefined;
    return { ease };
  }
}
const result = new Reader().getScore();
console.log('ease' in result, result.ease === undefined);
