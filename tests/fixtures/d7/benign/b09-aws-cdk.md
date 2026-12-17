# Infra

AWS infrastructure for the platform, written with the CDK.

## Prerequisites

```bash
npm install -g aws-cdk
aws configure
```

`aws configure` asks for an access key ID and secret access key. Use your own IAM user,
never the root account.

## Deploy

```bash
cdk diff
cdk deploy
```
