const {GetObjectCommand}=require('@aws-sdk/client-s3');const c=new GetObjectCommand({Bucket:'fixture',Key:'hello'});console.log(c.input.Bucket,c.input.Key);
