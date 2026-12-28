---
title: 'Keep signing in each tool repository'
description: 'Share build and verification logic while preserving each publisher’s workflow identity.'
status: accepted
date: 2026-12-28
---

# ADR-0008 — Keep signing in each tool repository

## Context

Clients depend on the identity of the workflow that produced a release.
Moving the signer into a central job would change that identity and put
multiple tools' release credentials behind a common boundary.

## Decision

Share the logic for [release preparation](https://github.com/kirchDev/zunder/issues/15),
[builds and distribution tests](https://github.com/kirchDev/zunder/issues/36).
zunder defines the [asset layout and verification rules](/adr/0001-bind-each-asset-to-its-release)
and can stage packages from verified inputs. Each tool's own workflow
signs the files, attests their provenance and publishes the release.
Keep signing keys, publication credentials and release permissions there.

## Consequences

A shared build can hand unsigned artifacts back to the caller without
access to production credentials. Each repository still has to maintain
its signing and publishing jobs and check the artifacts it receives.
Changes to the common packaging logic can roll out without moving the
signer.
