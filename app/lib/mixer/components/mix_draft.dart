import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../core/mix_draft.dart';
import '../../design.dart';
import '../../palette.dart';
import '../design.dart';

/// A draft is local. Only the selected rows of a fresh comparison can
/// leave this editor and go to the mixer.
Future<void> showMixDraft(BuildContext context, MixDraftStore store) async {
  try {
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _DraftView(store),
    );
  } finally {
    store.cancelMixDraft();
  }
}

class _DraftView extends StatefulWidget {
  final MixDraftStore store;
  const _DraftView(this.store);
  @override
  State<_DraftView> createState() => _DraftViewState();
}

enum _DraftAction { pull, discard }

enum _DraftPage { edit, connect, compare }

class _DraftViewState extends State<_DraftView> {
  MixDraftStore get store => widget.store;
  String? active;
  _DraftPage page = _DraftPage.edit;
  bool stopping = false;
  bool get comparing => page != _DraftPage.edit;
  MixDraftState get current => store.mixDraft.value;

  @override
  void initState() {
    super.initState();
    if (!current.busy) unawaited(store.inspectMixDraft());
  }

  Future<void> _action(_DraftAction action) async {
    final state = current;
    if (state.busy) return;
    final discard = action == _DraftAction.discard;
    if (!discard && !state.canPull) return;
    final previous = state.draft;
    if (previous != null && (discard || previous.changes > 0)) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: Text(discard ? 'Discard draft?' : 'Replace draft?'),
          content: Text(
            discard
                ? 'The live mix stays as it is.'
                : 'Read Main again and replace local edits.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: Text(discard ? 'Discard' : 'Replace'),
            ),
          ],
        ),
      );
      if (!mounted ||
          confirmed != true ||
          current.busy ||
          !identical(current.draft, previous)) {
        return;
      }
    }
    setState(() {
      active = null;
      page = _DraftPage.edit;
    });
    if (discard) {
      store.discardMixDraft();
    } else {
      await store.pullMixDraft(replace: previous != null);
    }
  }

  void _back() {
    if (current.applying) {
      if (stopping) return;
      setState(() => stopping = true);
      store.cancelMixDraft();
    } else if (comparing) {
      store.cancelMixDraft();
      setState(() {
        page = _DraftPage.edit;
        stopping = false;
      });
    } else {
      Navigator.of(context).pop();
    }
  }

  Future<void> _compare() async {
    if (current.busy || !current.canCompare) return;
    setState(() {
      stopping = false;
      page = _DraftPage.compare;
    });
    await store.compareMixDraft();
  }

  Future<void> _reviewMixer() async {
    if (current.busy || !current.canRebase) return;
    setState(() {
      stopping = false;
      active = null;
      page = _DraftPage.connect;
    });
    await store.previewMixDraftRebase();
  }

  void _keepEdits(MixDraftRebase preview) {
    if (!identical(current.rebase, preview) ||
        !current.canRebase ||
        !preview.canAccept) {
      return;
    }
    store.acceptMixDraftRebase(preview);
    if (mounted && current.attached) setState(() => page = _DraftPage.edit);
  }

  Future<void> _discardEdit(
    MixDraft draft,
    MixDraftRebase preview,
    MixDraftRebaseRow row,
    String title,
  ) async {
    if (!identical(current.rebase, preview) || current.busy) return;
    final accepted = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Discard this edit?'),
        content: Text(title),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Discard'),
          ),
        ],
      ),
    );
    if (!mounted ||
        accepted != true ||
        current.busy ||
        !identical(current.rebase, preview) ||
        !identical(current.draft, draft)) {
      return;
    }
    store.resetMixDraftInput(row.key);
    if (!identical(current.draft, draft)) {
      setState(() => page = _DraftPage.edit);
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return ValueListenableBuilder<MixDraftState>(
      valueListenable: store.mixDraft,
      builder: (context, state, _) {
        final draft = state.draft;
        final checking = page == _DraftPage.connect;
        final preview = checking ? state.rebase : null;
        final review = checking ? null : state.review;
        final progress = state.progress;
        final receipt = page == _DraftPage.compare && progress != null;
        final reviewing = comparing && review != null && !receipt;
        final rows = draft?.rows ?? state.blockedRows;
        final selected = state.selected;
        final label = checking
            ? 'Review mixer'
            : receipt
            ? 'Result'
            : comparing
            ? 'Compare'
            : 'Mix draft';
        final notice = state.storageError ?? state.message;
        final detached = !comparing && !state.attached && draft != null;
        final count = receipt
            ? progress.rows.length
            : reviewing
            ? review.rows.length
            : comparing
            ? 1
            : rows.length;
        final desired = preview != null
            ? (224.0 + preview.rows.length * 114).clamp(328.0, 650.0)
            : comparing
            ? (143.0 + count * (receipt ? 44 : 77) + (notice == null ? 0 : 44))
                  .clamp(218.0, 640.0)
            : (207.0 + count * 56).clamp(256.0, 680.0);
        final backInFooter = receipt || reviewing && review.selectable.isEmpty;
        return PopScope(
          canPop: !state.applying && !comparing,
          onPopInvokedWithResult: (popped, _) {
            if (!popped) _back();
          },
          child: Dialog(
            insetPadding: const EdgeInsets.all(14),
            shape: const RoundedRectangleBorder(
              borderRadius: AppDesign.radius,
            ),
            backgroundColor: p.panel,
            clipBehavior: Clip.antiAlias,
            child: SizedBox(
              width: 472,
              height: desired,
              child: Column(
                children: [
                  Row(
                    children: [
                      if (comparing && !backInFooter)
                        IconButton(
                          onPressed: state.applying ? null : _back,
                          tooltip: 'Back to draft',
                          icon: const Icon(Icons.arrow_back),
                        )
                      else if (!comparing)
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 14),
                          child: Icon(Icons.edit_note_outlined, color: p.bus),
                        )
                      else
                        const SizedBox(width: 16),
                      Expanded(
                        child: Text(
                          label,
                          style: mixerType(
                            context,
                            18,
                            weight: FontWeight.w700,
                          ),
                        ),
                      ),
                      if (!comparing && draft != null)
                        PopupMenuButton<_DraftAction>(
                          tooltip: 'Draft actions',
                          enabled: !state.busy,
                          icon: const Icon(Icons.more_horiz),
                          onSelected: _action,
                          itemBuilder: (_) => [
                            PopupMenuItem(
                              value: _DraftAction.pull,
                              enabled: state.canPull,
                              child: const Text('Read Main again'),
                            ),
                            const PopupMenuItem(
                              value: _DraftAction.discard,
                              child: Text('Discard draft'),
                            ),
                          ],
                        ),
                      if (!state.applying)
                        IconButton(
                          tooltip: 'Close',
                          onPressed: () => Navigator.of(context).pop(),
                          icon: const Icon(Icons.close),
                        ),
                    ],
                  ),
                  SizedBox(
                    height: 2,
                    child: state.busy || state.saving
                        ? LinearProgressIndicator(color: p.bus)
                        : ColoredBox(color: p.line),
                  ),
                  if (detached)
                    _identity(Icons.history, draft.sourceLabel, 'Saved draft'),
                  if (notice != null && notice.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(12, 8, 12, 4),
                      child: Semantics(
                        liveRegion: true,
                        child: Text(
                          notice,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: mixerType(context, 14, color: p.amber),
                        ),
                      ),
                    ),
                  Expanded(
                    child: switch ((draft, comparing)) {
                      (final MixDraft draft, _) when preview != null => _resume(
                        draft,
                        preview,
                      ),
                      (null, _) when rows.isNotEmpty => ListView.builder(
                        itemCount: rows.length,
                        itemBuilder: (_, i) => _blocked(rows[i], i),
                      ),
                      (null, _) => Center(
                        child: SingleChildScrollView(
                          child: Column(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Icon(
                                Icons.cloud_download_outlined,
                                size: 32,
                                color: p.bus,
                              ),
                              const SizedBox(height: 8),
                              Text(
                                'Main levels and mutes',
                                style: mixerType(context, 16),
                              ),
                            ],
                          ),
                        ),
                      ),
                      (final MixDraft draft, false) => _editor(state, draft),
                      (final MixDraft draft, true) => _comparison(state, draft),
                    },
                  ),
                  Padding(
                    padding: const EdgeInsets.all(12),
                    child: SizedBox(
                      width: double.infinity,
                      height: 48,
                      child: switch (state) {
                        _ when state.applying => OutlinedButton(
                          onPressed: stopping ? null : _back,
                          child: Text(stopping ? 'Stopping…' : 'Stop'),
                        ),
                        _ when receipt => FilledButton(
                          onPressed: _back,
                          child: const Text('Done'),
                        ),
                        _ when preview != null && preview.canAccept =>
                          FilledButton(
                            onPressed: state.canRebase
                                ? () => _keepEdits(preview)
                                : null,
                            child: Text(
                              preview.rows.every(
                                    (row) =>
                                        row.status ==
                                        MixDraftDifferenceStatus.matched,
                                  )
                                  ? 'Use mixer values'
                                  : 'Keep edits',
                            ),
                          ),
                        _ when checking || detached && state.canRebase =>
                          FilledButton(
                            onPressed: state.canRebase ? _reviewMixer : null,
                            child: Text(
                              checking ? 'Review again' : 'Review mixer',
                            ),
                          ),
                        _ when reviewing && review.selectable.isNotEmpty =>
                          FilledButton(
                            onPressed:
                                !state.busy &&
                                    state.canApply &&
                                    selected.isNotEmpty
                                ? () => store.applyMixDraft(review)
                                : null,
                            child: Text(
                              selected.isEmpty
                                  ? 'Select inputs'
                                  : 'Apply · ${selected.length}',
                            ),
                          ),
                        _ when reviewing => OutlinedButton(
                          onPressed: _back,
                          child: const Text('Back to draft'),
                        ),
                        _ when draft == null => FilledButton(
                          onPressed: state.canPull && !state.busy
                              ? () => _action(_DraftAction.pull)
                              : null,
                          child: const Text('Read Main'),
                        ),
                        _
                            when detached &&
                                state.canPull &&
                                draft.changes == 0 =>
                          FilledButton(
                            onPressed: () => _action(_DraftAction.pull),
                            child: const Text('Read Main again'),
                          ),
                        _ when detached => Center(
                          child: Text(
                            state.canPull
                                ? 'Check mixer and access'
                                : 'Local only',
                            style: mixerType(context, 14, color: p.mutedText),
                          ),
                        ),
                        _ => FilledButton(
                          onPressed: state.canCompare && !state.busy
                              ? _compare
                              : null,
                          child: Text(
                            comparing
                                ? 'Compare again'
                                : draft.changes == 0
                                ? 'Compare'
                                : 'Compare · ${draft.changes}',
                          ),
                        ),
                      },
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  String _label(MixDraftInput row, int i) =>
      row.name.trim().isEmpty ? 'Input ${i + 1}' : '${i + 1}  ${row.name}';

  Widget _blocked(MixDraftInput row, int index) {
    final p = ConsolePalette.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      child: Row(
        children: [
          Expanded(
            child: Text(
              _label(row, index),
              style: mixerType(context, 15, color: p.mutedText),
            ),
          ),
          Icon(Icons.lock_outline, size: 15, color: p.mutedText),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              row.blocked!,
              style: mixerType(context, 14, color: p.mutedText),
            ),
          ),
        ],
      ),
    );
  }

  Widget _editor(MixDraftState state, MixDraft draft) {
    final p = ConsolePalette.of(context);
    final rows = draft.rows;
    return ListView.separated(
      key: ValueKey(draft.captureId),
      padding: EdgeInsets.zero,
      itemCount: rows.length,
      separatorBuilder: (_, _) =>
          Divider(height: 1, thickness: 1, color: p.line),
      itemBuilder: (_, i) {
        final row = rows[i];
        if (row.blocked != null) return _blocked(row, i);
        final tick = row.tick!, muted = row.muted!;
        final open = active == row.key;
        final label = _label(row, i);
        final value = draft.labelAt(tick);
        void expand() {
          if (state.busy || current.draft?.captureId != draft.captureId) return;
          setState(() => active = open ? null : row.key);
        }

        return Material(
          color: open ? p.selected : p.panel,
          child: Column(
            children: [
              Semantics(
                button: true,
                expanded: open,
                label:
                    '$label, $value, ${muted ? 'muted' : 'open'}${row.changed ? ', edited' : ''}',
                onTap: expand,
                excludeSemantics: true,
                child: InkWell(
                  onTap: state.busy ? null : expand,
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(14, 12, 14, 10),
                    child: Column(
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Text(
                                label,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: mixerType(
                                  context,
                                  16,
                                  weight: FontWeight.w600,
                                ),
                              ),
                            ),
                            if (!open) ...[
                              const SizedBox(width: 6),
                              Icon(
                                muted
                                    ? Icons.volume_off
                                    : Icons.volume_up_outlined,
                                size: 18,
                                color: row.muteChanged
                                    ? p.accent
                                    : muted
                                    ? p.mute
                                    : p.mutedText,
                              ),
                            ],
                            const SizedBox(width: 10),
                            Text(
                              value,
                              style: mixerType(
                                context,
                                15,
                                color: row.levelChanged ? p.accent : p.text,
                                weight: FontWeight.w600,
                              ),
                            ),
                          ],
                        ),
                        if (!open) ...[
                          const SizedBox(height: 9),
                          LinearProgressIndicator(
                            value: tick / draft.intervals,
                            minHeight: 2,
                            color: row.levelChanged ? p.accent : p.bus,
                            backgroundColor: p.control,
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ),
              if (open) _controls(state, draft, row),
            ],
          ),
        );
      },
    );
  }

  Widget _controls(MixDraftState state, MixDraft draft, MixDraftInput row) {
    final p = ConsolePalette.of(context);
    final tick = row.tick!, muted = row.muted!;
    bool currentInput() =>
        !comparing &&
        active == row.key &&
        current.draft?.captureId == draft.captureId &&
        current.canEdit;
    void move(double next) {
      if (currentInput()) store.editMixDraftFader(row.key, next.round());
    }

    Widget step(int by) => IconButton(
      tooltip: by < 0 ? 'Lower one step' : 'Raise one step',
      onPressed: state.canEdit && draft.grid.valid(tick + by)
          ? () {
              if (identical(current.draft, draft)) move((tick + by).toDouble());
            }
          : null,
      icon: Icon(by < 0 ? Icons.remove : Icons.add),
    );
    return Padding(
      padding: const EdgeInsets.fromLTRB(3, 0, 3, 5),
      child: Column(
        children: [
          Row(
            children: [
              step(-1),
              Expanded(
                child: SliderTheme(
                  data: SliderTheme.of(context).copyWith(
                    overlayShape: const RoundSliderOverlayShape(
                      overlayRadius: 16,
                    ),
                    tickMarkShape: SliderTickMarkShape.noTickMark,
                  ),
                  child: Slider(
                    key: ValueKey((draft.captureId, row.key)),
                    value: tick.toDouble(),
                    max: draft.intervals.toDouble(),
                    divisions: draft.intervals,
                    activeColor: p.accent,
                    inactiveColor: p.control,
                    semanticFormatterCallback: (x) => draft.labelAt(x.round()),
                    onChanged: state.canEdit ? move : null,
                  ),
                ),
              ),
              step(1),
            ],
          ),
          Row(
            children: [
              const SizedBox(width: 11),
              Expanded(
                child: Text(
                  row.source,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: mixerType(context, 14, color: p.mutedText),
                ),
              ),
              if (row.changed)
                IconButton(
                  tooltip: 'Reset input',
                  icon: const Icon(Icons.undo),
                  onPressed: state.canEdit
                      ? () {
                          if (currentInput() &&
                              identical(current.draft, draft)) {
                            store.resetMixDraftInput(row.key);
                          }
                        }
                      : null,
                ),
              IconButton(
                tooltip: muted ? 'Unmute in draft' : 'Mute in draft',
                icon: Icon(
                  muted ? Icons.volume_off : Icons.volume_up_outlined,
                  color: !state.canEditMute
                      ? p.mutedText
                      : row.muteChanged
                      ? p.accent
                      : muted
                      ? p.mute
                      : p.text,
                ),
                onPressed: state.canEditMute
                    ? () {
                        if (currentInput() && identical(current.draft, draft)) {
                          store.editMixDraftMute(row.key, !muted);
                        }
                      }
                    : null,
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _identity(IconData icon, String label, String semantic) {
    final p = ConsolePalette.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 4),
      child: Row(
        children: [
          Icon(icon, size: 17, color: p.mutedText, semanticLabel: semantic),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              label,
              style: mixerType(context, 14, color: p.mutedText),
            ),
          ),
        ],
      ),
    );
  }

  Widget _resume(MixDraft draft, MixDraftRebase preview) {
    final p = ConsolePalette.of(context);
    final locations = {
      for (final (index, row) in draft.rows.indexed)
        row.key: _label(row, index),
    };
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        _identity(Icons.history, preview.sourceLabel, 'Saved draft'),
        _identity(Icons.tune, preview.destinationLabel, 'Connected mixer'),
        const SizedBox(height: 8),
        for (final row in preview.rows) ...[
          Divider(height: 1, thickness: 1, color: p.line),
          _resumeRow(draft, preview, row, locations[row.key] ?? row.key),
        ],
      ],
    );
  }

  Widget _resumeRow(
    MixDraft draft,
    MixDraftRebase preview,
    MixDraftRebaseRow row,
    String label,
  ) {
    final p = ConsolePalette.of(context);
    final blocked =
        row.status == MixDraftDifferenceStatus.conflict ||
        row.status == MixDraftDifferenceStatus.blocked;
    final matches = row.status == MixDraftDifferenceStatus.matched;
    return Padding(
      padding: EdgeInsets.fromLTRB(16, 12, blocked ? 4 : 16, 12),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    if (blocked || matches) ...[
                      Icon(
                        blocked ? Icons.lock_outline : Icons.done,
                        color: blocked ? p.amber : p.accent,
                        size: 18,
                      ),
                      const SizedBox(width: 6),
                    ],
                    Expanded(
                      child: Text(
                        label,
                        style: mixerType(context, 16, weight: FontWeight.w600),
                      ),
                    ),
                  ],
                ),
                _difference(
                  row.status,
                  row.desired,
                  baseline: row.baseline,
                  live: row.live,
                  reason: row.reason,
                ),
              ],
            ),
          ),
          if (blocked)
            IconButton(
              tooltip: 'Discard edit for $label',
              onPressed: current.canEdit && !current.busy
                  ? () => _discardEdit(draft, preview, row, label)
                  : null,
              icon: const Icon(Icons.undo),
            ),
        ],
      ),
    );
  }

  Widget _comparison(MixDraftState state, MixDraft draft) {
    final p = ConsolePalette.of(context);
    final progress = state.progress;
    final review = state.review;
    String title(String key) {
      final index = draft.rows.indexWhere((r) => r.key == key);
      return index < 0 ? key : _label(draft.rows[index], index);
    }

    if (progress != null) {
      final verified = progress.verified;
      final status = switch (progress.status) {
        MixDraftApplyStatus.applied => '$verified verified',
        MixDraftApplyStatus.partial => '$verified verified · partial',
        MixDraftApplyStatus.cancelled => 'Stopped · $verified verified',
        MixDraftApplyStatus.expired => 'Review expired',
        MixDraftApplyStatus.rejected => 'Changes blocked',
        MixDraftApplyStatus.unconfirmed => 'Unconfirmed · $verified verified',
      };
      return ListView(
        padding: const EdgeInsets.fromLTRB(16, 10, 16, 0),
        children: [
          Semantics(
            liveRegion: true,
            child: Text(
              status,
              style: mixerType(
                context,
                16,
                color: progress.status == MixDraftApplyStatus.applied
                    ? p.accent
                    : p.amber,
                weight: FontWeight.w600,
              ),
            ),
          ),
          for (final row in progress.rows)
            Padding(
              padding: const EdgeInsets.only(top: 10),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      '${title(row.key)} · ${row.field == MixDraftField.fader ? 'Level' : 'Mute'}',
                      style: mixerType(context, 15),
                    ),
                  ),
                  if (row.status == MixDraftReceiptStatus.verified)
                    Icon(Icons.check, color: p.accent, semanticLabel: 'Verified')
                  else
                    Flexible(
                      child: Text(
                        row.reason ??
                            switch (row.status) {
                              MixDraftReceiptStatus.pending => 'Skipped',
                              MixDraftReceiptStatus.blocked => 'Blocked',
                              _ => 'Unconfirmed',
                            },
                        style: mixerType(context, 14, color: p.amber),
                      ),
                    ),
                ],
              ),
            ),
        ],
      );
    }
    if (review == null) {
      return Center(
        child: state.busy
            ? Text(
                state.applying ? 'Applying…' : 'Reading Main…',
                style: mixerType(context, 15),
              )
            : Icon(Icons.refresh, size: 32, color: p.mutedText),
      );
    }
    final byInput = <String, List<MixDraftDifference>>{};
    for (final row in review.rows) {
      (byInput[row.key] ??= []).add(row);
    }
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        for (final e in byInput.entries)
          _compareInput(state, review, title(e.key), e.key, e.value),
      ],
    );
  }

  Widget _compareInput(
    MixDraftState state,
    MixDraftReview review,
    String title,
    String key,
    List<MixDraftDifference> changes,
  ) {
    final p = ConsolePalette.of(context);
    final picked = state.selected.contains(key);
    final selectable = review.selectable.contains(key);
    void choose() {
      if (selectable && !current.busy && identical(current.review, review)) {
        store.selectMixDraftInput(key, !current.selected.contains(key));
      }
    }

    return Material(
      color: picked ? p.selectionFill : p.panel,
      child: Semantics(
        container: true,
        excludeSemantics: selectable,
        label: selectable
            ? [
                title,
                for (final row in changes)
                  if (row.status == MixDraftDifferenceStatus.matched)
                    'Already set to ${row.desired}'
                  else
                    '${row.live} to ${row.desired}',
              ].join(', ')
            : null,
        checked: selectable ? picked : null,
        enabled: selectable ? !state.busy : null,
        onTap: selectable && !state.busy ? choose : null,
        child: InkWell(
          onTap: selectable && !state.busy ? choose : null,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(6, 10, 14, 10),
            child: Row(
              children: [
                SizedBox(
                  width: 48,
                  child: selectable
                      ? Checkbox(
                          value: picked,
                          onChanged: state.busy ? null : (_) => choose(),
                        )
                      : changes.every(
                          (r) => r.status == MixDraftDifferenceStatus.matched,
                        )
                      ? Icon(Icons.done, color: p.accent)
                      : Icon(Icons.lock_outline, color: p.amber),
                ),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        style: mixerType(context, 16, weight: FontWeight.w600),
                      ),
                      for (final row in changes)
                        _difference(
                          row.status,
                          row.desired,
                          baseline: row.baseline,
                          live: row.live,
                          reason: row.reason,
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _difference(
    MixDraftDifferenceStatus status,
    String desired, {
    String? baseline,
    String? live,
    String? reason,
  }) {
    final p = ConsolePalette.of(context);
    final lead = switch (status) {
      MixDraftDifferenceStatus.matched => 'Already set',
      MixDraftDifferenceStatus.conflict => 'Conflict',
      MixDraftDifferenceStatus.blocked => reason ?? 'Unavailable',
      _ => null,
    };
    final matches = status == MixDraftDifferenceStatus.matched;
    final warning = lead != null && !matches;
    return Padding(
      padding: const EdgeInsets.only(top: 5),
      child: Wrap(
        spacing: 7,
        runSpacing: 3,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          if (lead != null)
            Text(
              lead,
              style: mixerType(
                context,
                14,
                color: warning ? p.amber : p.mutedText,
              ),
            ),
          if (!matches && live != null) ...[
            Text(live, style: mixerType(context, 15, color: p.mutedText)),
            Icon(
              Icons.arrow_forward,
              size: 15,
              color: p.mutedText,
              semanticLabel: 'to',
            ),
          ],
          Text(
            desired,
            style: mixerType(
              context,
              15,
              color: warning ? p.mutedText : p.text,
              weight: FontWeight.w600,
            ),
          ),
          if (status == MixDraftDifferenceStatus.conflict && baseline != null)
            Text(
              'Was $baseline',
              style: mixerType(context, 14, color: p.mutedText),
            ),
        ],
      ),
    );
  }
}
