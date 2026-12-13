import { describe, expect, it } from 'vitest';

import { remoteProjectId } from './remote-projects/identity';
import {
  duplicateReference,
  duplicateTargetKey,
  parseDuplicateReference,
  prioritizeExactDuplicateTargets,
  relationTargetProject,
  resolveDuplicateReferenceTarget,
  ticketCloseReasonLabel,
  validateTicketClose,
} from './ticket-close';

const source = {
  id: 'source',
  slug: 'HS2-SELF',
  title: 'Same',
  projectId: 'alpha',
  projectName: 'Alpha',
  connectionId: 'git-alpha',
  nativeId: 'source',
  qualifiedId: 'git-alpha:source',
};
const target = {
  id: 'target',
  slug: 'HS2-TARGET',
  title: 'Canonical',
  projectId: 'beta',
  projectName: 'Beta',
  connectionId: 'git-beta',
  nativeId: 'target',
  qualifiedId: 'git-beta:target',
};
const sameSlug = {
  ...target,
  id: 'collision',
  projectId: 'gamma',
  projectName: 'Gamma',
  connectionId: 'git-gamma',
  nativeId: 'collision',
  qualifiedId: 'git-gamma:collision',
};

describe('structured ticket close outcomes', () => {
  it('requires a distinct canonical ticket only for duplicates', () => {
    expect(validateTicketClose('completed', source)).toBe('');
    expect(validateTicketClose('duplicate', source)).toContain('Select');
    expect(validateTicketClose('duplicate', source, source)).toContain('itself');
    expect(
      validateTicketClose('duplicate', source, {
        ...target,
        projectId: source.projectId,
        projectName: source.projectName,
      }),
    ).toBe('');
  });

  it('keeps project, connection, and native identity exact across persistence', () => {
    expect(duplicateTargetKey(target)).toBe('beta::git-beta%3Atarget');
    expect(duplicateReference(target)).toEqual({ project_id: 'beta', connection_id: 'git-beta', native_id: 'target' });
    expect(parseDuplicateReference('@beta/git-beta:ENG:42')).toEqual({
      project_id: 'beta',
      connection_id: 'git-beta',
      native_id: 'ENG:42',
    });
    expect(parseDuplicateReference('01ARZ3NDEKTSV4RRFFQ69G5FC0')).toBeUndefined();
  });

  it('distinguishes same-slug tickets and rejects a target from another project (HS2-G0X8KH)', () => {
    expect(sameSlug.slug).toBe(target.slug);
    expect(duplicateTargetKey(sameSlug)).not.toBe(duplicateTargetKey(target));
    expect(validateTicketClose('duplicate', source, { ...source, projectId: 'other', projectName: 'Other' })).toBe(
      'Select a ticket from this project.',
    );
  });

  it('puts every exact ticket number first while preserving provider order within both groups', () => {
    const first = { ...target, slug: 'HS2-TAR', id: 'first' },
      second = { ...target, slug: 'hs2-target', id: 'second' },
      third = { ...target, slug: 'HS2-TARGET', id: 'third' },
      last = { ...target, slug: 'HS2-TARGET-OLD', id: 'last' };
    expect(prioritizeExactDuplicateTargets([first, second, last, third], ' hs2-target ')).toEqual([
      second,
      third,
      first,
      last,
    ]);
  });

  it('presents every persisted close reason in human language', () => {
    expect(
      ['completed', 'not_planned', 'duplicate', 'obsolete', 'works_as_designed'].map((value) =>
        ticketCloseReasonLabel(value as never),
      ),
    ).toEqual(['Completed', 'Not planned', 'Duplicate', 'Obsolete', 'Works as designed']);
  });

  it('resolves readable duplicate targets even when they are absent from loaded ticket pages', async () => {
    const projects = [
      { id: 'alpha', name: 'Alpha' },
      { id: 'beta', name: 'Beta' },
    ];
    const load = async (project: (typeof projects)[number], id: string) => {
      if (project.id !== 'beta' || id !== 'git-beta:target') throw new Error('not found');
      return {
        id: 'target',
        slug: 'HS2-TARGET',
        title: 'Canonical',
        connection_id: 'git-beta',
        native_id: 'target',
        qualified_id: 'git-beta:target',
      };
    };
    const resolved = await resolveDuplicateReferenceTarget('@beta/git-beta:target', projects, load);
    expect(resolved).toMatchObject(target);
    await expect(resolveDuplicateReferenceTarget('@missing/git:target', projects, load)).resolves.toBeUndefined();
  });

  it('only resolves a legacy internal id when exactly one open project owns it', async () => {
    const projects = [
      { id: 'alpha', name: 'Alpha' },
      { id: 'beta', name: 'Beta' },
    ];
    const ticket = {
      id: 'legacy',
      slug: 'HS2-LEGACY',
      title: 'Legacy target',
      connection_id: 'git',
      native_id: 'legacy',
      qualified_id: 'git:legacy',
    };
    const unique = await resolveDuplicateReferenceTarget('legacy', projects, async (project) => {
      if (project.id === 'alpha') return ticket;
      throw new Error('not found');
    });
    expect(unique?.slug).toBe('HS2-LEGACY');
    await expect(resolveDuplicateReferenceTarget('legacy', projects, async () => ticket)).resolves.toBeUndefined();
  });
});

describe('relation targets across servers (HS2-4SPTA4)', () => {
  const A = '01ARZ3NDEKTSV4RRFFQ69G5FAV',
    B = '01ARZ3NDEKTSV4RRFFQ69G5FAW';
  const projects = [
    { id: 'demo' },
    { id: remoteProjectId(A, 'demo') },
    { id: remoteProjectId(B, 'demo') },
    { id: remoteProjectId(A, 'docs') },
  ];

  it('maps a remote ticket reference to its own host’s tab, never a same-named checkout elsewhere', () => {
    expect(relationTargetProject(projects, 'demo', remoteProjectId(A, 'docs'))?.id).toBe(remoteProjectId(A, 'demo'));
    expect(relationTargetProject(projects, 'demo', remoteProjectId(B, 'demo'))?.id).toBe(remoteProjectId(B, 'demo'));
    expect(relationTargetProject(projects, 'docs', remoteProjectId(B, 'demo'))).toBeUndefined();
  });

  it('keeps local references local and resolves a composite id that names the source tab', () => {
    expect(relationTargetProject(projects, 'demo', 'demo')?.id).toBe('demo');
    expect(relationTargetProject(projects, 'demo', undefined)?.id).toBe('demo');
    expect(relationTargetProject(projects, remoteProjectId(A, 'docs'), remoteProjectId(A, 'docs'))?.id).toBe(
      remoteProjectId(A, 'docs'),
    );
  });

  it('writes a native checkout id and resolves it on the ticket’s own server (HS2-G0X8KH)', async () => {
    const remote = remoteProjectId(A, 'demo');
    expect(duplicateReference({ ...target, projectId: remote })).toEqual({
      project_id: 'demo',
      connection_id: 'git-beta',
      native_id: 'target',
    });
    const matched = await resolveDuplicateReferenceTarget(
      '@demo/git-beta:target',
      projects.map(({ id }) => ({ id, name: id })),
      async (project, id) => {
        expect(project.id).toBe(remote);
        expect(id).toBe('git-beta:target');
        return {
          id: target.id,
          slug: target.slug,
          title: target.title,
          connection_id: target.connectionId,
          native_id: target.nativeId,
          qualified_id: target.qualifiedId,
        };
      },
      remote,
    );
    expect(matched?.projectId).toBe(remote);
  });
});
