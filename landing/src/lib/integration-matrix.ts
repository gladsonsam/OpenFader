import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

// Build-time only. The website and developer tools read the same checked catalogue.
function catalogueScript(): string {
  let directory = resolve(process.cwd());
  while (true) {
    const script = join(directory, 'scripts/mixer-lab/integration_matrix.py');
    if (existsSync(script)) return script;
    const parent = dirname(directory);
    if (parent === directory) throw new Error('Cannot locate the OpenFader integration catalogue. Build from the repository.');
    directory = parent;
  }
}
const script = catalogueScript();
export interface MatrixModel { id: string; brand: string; name: string; family: string; scope: string; status: string }
export interface MatrixFeature { id: string; label: string; scope: string }
export interface MatrixCell { id: string; model: string; feature: string; state: string; label: string; note: string | null }
export const matrix: { models: MatrixModel[]; features: MatrixFeature[]; cells: MatrixCell[] } = JSON.parse(
  execFileSync('python3', [script, 'report', '--format', 'public-json'], { encoding: 'utf8', maxBuffer: 8 * 1024 * 1024 }),
);
