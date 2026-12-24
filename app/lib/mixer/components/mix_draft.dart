import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../core/mix_draft.dart';
import '../../core/strip_name.dart';
import '../../u4law.dart' show dbToPos, faderDb;
import '../../ui/console.dart';
import '../design.dart';

/// A draft is local. Only the selected rows of a fresh comparison can
/// leave this editor and go to the mixer.
Future<void> showMixDraft(BuildContext context, MixDraftStore store) async {
  try {
    await showConsoleDialog<void>(context,
      barrierDismissible: false,
      builder: (_) => _DraftView(store),
    );
  } finally {
    store.cancelMixDraft();
  }
}

/// Where a step is on the slider. Steps that are even in dB are laid out like
/// the faders of the mixer page.
double _positionOf(MixDraft draft, int tick) => draft.grid.evenDb
    ? dbToPos(draft.dbAt(tick))
    : tick / draft.intervals;

int _tickAt(MixDraft draft, double position) => draft.grid.evenDb
    ? draft.grid.tickOf(faderDb(position))
    : (position * draft.intervals).round();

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
    // Reading reports its progress at once, which must not happen in a build.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !current.busy) unawaited(store.inspectMixDraft());
    });
  }

  Future<void> _action(_DraftAction action) async {
    final state = current;
    if (state.busy) return;
    final discard = action == _DraftAction.discard;
    if (!discard && !state.canPull) return;
    final previous = state.draft;
    if (previous != null && (discard || previous.changes > 0)) {
      final confirmed = await showConsoleConfirmation(
        context,
        title: discard ? 'Discard draft?' : 'Replace draft?',
        message: discard
            ? 'The live mix stays as it is.'
            : 'Read Main again and replace local edits.',
        confirmLabel: discard ? 'Discard' : 'Replace',
      );
      if (!mounted ||
          !confirmed ||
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
    final accepted = await showConsoleConfirmation(
      context,
      title: 'Discard this edit?',
      message: title,
      confirmLabel: 'Discard',
    );
    if (!mounted ||
        !accepted ||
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
        final rows = draft == null ? state.listed : _open(state);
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
            ? (264.0 + preview.rows.length * 114).clamp(360.0, 650.0)
            : comparing
            ? (184.0 + count * (receipt ? 44 : 77))
                  .clamp(264.0, 640.0)
            : (260.0 + count * 56).clamp(320.0, 680.0);
        // Nothing can be done with it until the mixer is there again.
        final waiting = detached &&
            !state.canRebase &&
            !(state.canPull && draft.changes == 0);
        final backInFooter = receipt || reviewing && review.selectable.isEmpty;
        return PopScope(
          canPop: !state.applying && !comparing,
          onPopInvokedWithResult: (popped, _) {
            if (!popped) _back();
          },
          child: ConsoleToolPanel(
            title: label,
            maxWidth: 472,
            height: desired,
            busy: state.busy || state.saving,
            leading: comparing && !backInFooter
                ? ConsoleIconButton(
                    label: 'Back to draft',
                    onPressed: state.applying ? null : _back,
                    child: const Icon(Icons.arrow_back),
                  )
                : null,
            end: state.applying ? const SizedBox.shrink() : null,
            keys: [
              if (!comparing && draft != null) ...[
                ConsoleKey(
                  expand: true,
                  label: 'Discard',
                  semanticLabel: 'Discard draft',
                  onPressed: state.busy
                      ? null
                      : () => _action(_DraftAction.discard),
                ),
                if (state.canPull && !(detached && draft.changes == 0))
                  ConsoleKey(
                    expand: true,
                    label: 'Read again',
                    semanticLabel: 'Read Main again',
                    onPressed: state.busy
                        ? null
                        : () => _action(_DraftAction.pull),
                  ),
              ],
              if (!waiting)
                switch (state) {
                        _ when state.applying => ConsoleKey(expand: true, label: stopping ? 'Stopping…' : 'Stop', onPressed: stopping ? null : _back),
                        _ when receipt => ConsoleKey(expand: true, label: 'Done', on: true, tone: ConsoleKeyTone.accent, onPressed: _back),
                        _ when preview != null && preview.canAccept =>
                          ConsoleKey(expand: true, label: preview.rows.every(
                                    (row) =>
                                        row.status ==
                                        MixDraftDifferenceStatus.matched,
                                  )
                                  ? 'Use mixer values'
                                  : 'Keep edits', on: true, tone: ConsoleKeyTone.accent, onPressed: state.canRebase
                                ? () => _keepEdits(preview)
                                : null),
                        _ when checking || detached && state.canRebase =>
                          ConsoleKey(expand: true, label: checking ? 'Review again' : 'Review mixer', on: true, tone: ConsoleKeyTone.accent, onPressed: state.canRebase ? _reviewMixer : null),
                        _ when reviewing && review.selectable.isNotEmpty =>
                          ConsoleKey(expand: true, label: selected.isEmpty
                                  ? 'Select inputs'
                                  : 'Apply · ${selected.length}', on: true, tone: ConsoleKeyTone.accent, onPressed: !state.busy &&
                                    state.canApply &&
                                    selected.isNotEmpty
                                ? () => store.applyMixDraft(review)
                                : null),
                        _ when reviewing => ConsoleKey(expand: true, label: 'Back to draft', onPressed: _back),
                        _ when draft == null => ConsoleKey(expand: true, label: 'Read Main', on: true, tone: ConsoleKeyTone.accent, onPressed: state.canPull && !state.busy
                              ? () => _action(_DraftAction.pull)
                              : null),
                        _
                            when detached &&
                                state.canPull &&
                                draft.changes == 0 =>
                          ConsoleKey(expand: true, label: 'Read Main again', on: true, tone: ConsoleKeyTone.accent, onPressed: () => _action(_DraftAction.pull)),
                        _ => ConsoleKey(expand: true, label: comparing
                                ? 'Compare again'
                                : draft.changes == 0
                                ? 'Compare'
                                : 'Compare · ${draft.changes}', on: true, tone: ConsoleKeyTone.accent, onPressed: state.canCompare && !state.busy
                              ? _compare
                              : null),
                      },
            ],
            children: [
              if (detached || notice != null)
                ConsoleSections(
                  children: [
                    if (detached)
                      _identity(
                        Icons.history,
                        draft.sourceLabel,
                        'Saved draft',
                      ),
                    if (notice != null)
                      ConsolePanelNote(notice, tone: ConsoleTextTone.warning)
                    else if (waiting)
                      ConsolePanelNote(
                        state.canPull ? 'Check mixer and access' : 'Local only',
                      ),
                  ],
                ),
              Expanded(
                child: ConsoleSections(
                  children: [
                    Expanded(
                      child: ConsoleMoreBelow(
                        surface: p.well,
                        child: switch ((draft, comparing)) {
                      (final MixDraft draft, _) when preview != null => _resume(
                        draft,
                        preview,
                      ),
                      (null, _) when rows.isNotEmpty => ListView.builder(
                        itemCount: rows.length,
                        itemBuilder: (_, i) => _blocked(rows[i].$2, rows[i].$1),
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
                    ),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  String _label(MixDraftInput row, int i) {
    final name = row.name.trim(), place = store.placeOf(row.key);
    return name.isEmpty || sameStripName(name, place)
        ? place
        : '${i + 1}  $name';
  }

  /// What can be drafted. The rest is not listed.
  List<(int, MixDraftInput)> _open(MixDraftState state) => [
    for (final row in state.listed)
      if (row.$2.blocked == null) row,
  ];

  Widget _blocked(MixDraftInput row, int index) {
    final p = ConsolePalette.of(context);
    return Padding(
      padding: const EdgeInsets.all(12),
      child: Row(
        children: [
          Expanded(
            child: Text(
              _label(row, index),
              style: mixerType(context, 15, color: p.mutedText),
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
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
    final rows = _open(state);
    return ListView.separated(
      key: ValueKey(draft.captureId),
      padding: EdgeInsets.zero,
      itemCount: rows.length,
      separatorBuilder: (_, _) =>
          Divider(height: 1, thickness: 1, color: p.line),
      itemBuilder: (_, i) {
        final (index, row) = rows[i];
        final tick = row.tick!, muted = row.muted!;
        final open = active == row.key;
        final label = _label(row, index);
        final value = draft.labelAt(tick);
        void expand() {
          if (state.busy || current.draft?.captureId != draft.captureId) return;
          setState(() => active = open ? null : row.key);
        }

        return Material(
          color: open ? p.selected : p.rowSurface,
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
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: ConsoleShrink(child: Text(
                                label,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: mixerType(
                                  context,
                                  16,
                                  weight: FontWeight.w600,
                                ),
                              )),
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
                                    ? p.readable(p.mute)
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
                            value: _positionOf(draft, tick),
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
    final tick = row.tick!, muted = row.muted!;
    bool currentInput() =>
        !comparing &&
        active == row.key &&
        current.draft?.captureId == draft.captureId &&
        current.canEdit;
    void move(int next) {
      if (currentInput()) store.editMixDraftFader(row.key, next);
    }

    Widget step(int by) => ConsoleKey(
      expand: true,
      label: by < 0 ? 'Lower' : 'Raise',
      semanticLabel: by < 0 ? 'Lower one step' : 'Raise one step',
      onPressed: state.canEdit && draft.grid.valid(tick + by)
          ? () {
              if (identical(current.draft, draft)) move(tick + by);
            }
          : null,
    );
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        AppDesign.spaceMd,
        0,
        AppDesign.spaceMd,
        AppDesign.spaceMd,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          ConsoleSlider(
            key: ValueKey((draft.captureId, row.key)),
            headed: true,
            label: row.source,
            text: draft.labelAt(tick),
            spoken: (v) => draft.labelAt(_tickAt(draft, v)),
            showValue: false,
            value: _positionOf(draft, tick),
            min: 0,
            max: 1,
            // At least one step of the draft everywhere.
            increment: draft.grid.evenDb ? .0025 : 1 / draft.intervals,
            fillFromStart: true,
            resetEnabled: false,
            enabled: state.canEdit,
            onChanged: (v) => move(_tickAt(draft, v)),
          ),
          ConsoleKeys(
            fill: true,
            leastWidth: AppDesign.touchTarget * 1.5,
            children: [
              step(-1),
              step(1),
              ConsoleKey(
                expand: true,
                label: 'Mute',
                semanticLabel: 'Mute in draft',
                toggle: true,
                on: muted,
                tone: ConsoleKeyTone.mute,
                onPressed: state.canEditMute
                    ? () {
                        if (currentInput() && identical(current.draft, draft)) {
                          store.editMixDraftMute(row.key, !muted);
                        }
                      }
                    : null,
              ),
              if (row.changed)
                ConsoleKey(
                  expand: true,
                  label: 'Reset',
                  semanticLabel: 'Reset input',
                  onPressed: state.canEdit
                      ? () {
                          if (currentInput() &&
                              identical(current.draft, draft)) {
                            store.resetMixDraftInput(row.key);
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
      padding: AppDesign.panelPadding,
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
        for (final row in preview.rows) ...[
          Divider(height: 1, thickness: 1, color: p.line),
          _resumeRow(draft, preview, row, locations[row.key] ?? store.placeOf(row.key)),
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
                        blocked ? Icons.warning_amber : Icons.done,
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
            ConsoleIconButton(label: 'Discard edit for $label', onPressed: current.canEdit && !current.busy
                  ? () => _discardEdit(draft, preview, row, label)
                  : null, child: const Icon(Icons.undo)),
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
      return index < 0 ? store.placeOf(key) : _label(draft.rows[index], index);
    }

    if (progress != null) {
      final verified = progress.verified;
      final status = switch (progress.status) {
        MixDraftApplyStatus.applied => '$verified confirmed',
        MixDraftApplyStatus.partial => '$verified confirmed · partial',
        MixDraftApplyStatus.cancelled => 'Stopped · $verified confirmed',
        MixDraftApplyStatus.expired => 'Review expired',
        MixDraftApplyStatus.rejected => 'Changes blocked',
        MixDraftApplyStatus.unconfirmed => 'Unconfirmed · $verified confirmed',
      };
      return ListView(
        padding: const EdgeInsets.fromLTRB(12, 12, 12, 0),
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
                      '${title(row.key)} · ${row.field == MixDraftField.fader ? 'Fader' : 'Mute'}',
                      style: mixerType(context, 15),
                    ),
                  ),
                  if (row.status == MixDraftReceiptStatus.verified)
                    Icon(Icons.check, color: p.accent, semanticLabel: 'Confirmed')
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
        for (final (index, e) in byInput.entries.indexed) ...[
          if (index > 0) const ConsoleSectionLine(),
          _compareInput(state, review, title(e.key), e.key, e.value),
        ],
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
      color: picked ? p.selectionFill : p.rowSurface,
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
            padding: const EdgeInsets.fromLTRB(0, 12, 12, 12),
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
                      : Icon(Icons.warning_amber, color: p.amber),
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
