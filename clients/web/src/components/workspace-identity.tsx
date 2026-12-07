import { px } from '@kerfjs/ui/css-values';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';

/** The project name as Toolbar leading text; it hides at the narrowest toolbar widths. */
export function WorkspaceIdentity({
  projectName,
  id,
  headingLevel,
}: {
  projectName: string;
  id?: string;
  headingLevel?: 1 | 2 | 3 | 4 | 5 | 6;
}) {
  return (
    <ToolbarText
      className="workspace-header__identity"
      hideBelow={px(224)}
      text={projectName}
      id={id}
      size="large"
      headingLevel={headingLevel}
    />
  );
}
