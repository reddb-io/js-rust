import limit from 'p-limit';
async function run(){
console.log(await limit(1)(()=>42));

}
run();
