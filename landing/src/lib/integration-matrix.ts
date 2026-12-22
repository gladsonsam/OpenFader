import data from '../data/compatibility.json';

export interface MatrixModel { id: string; brand: string; name: string; family: string; scope: string; status: string }
export interface MatrixFeature { id: string; label: string; scope: string }
export interface MatrixCell { id: string; model: string; feature: string; state: string; label: string; note: string | null }
export const matrix: { models: MatrixModel[]; features: MatrixFeature[]; cells: MatrixCell[] } = data;
