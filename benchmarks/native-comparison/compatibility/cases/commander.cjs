const {Command}=require("commander");const app=new Command();app.option('--name <name>').parse(['node','demo','--name','Ada']);console.log(app.opts().name);
