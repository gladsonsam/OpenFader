import 'dart:convert';

import 'package:flutter/foundation.dart' show mapEquals;
import 'package:material_ui/material_ui.dart';

import '../core/in_sight.dart';
import '../core/mixer_file.dart';
import '../core/native_library.dart';
import '../core/native_library_policy.dart';
import '../core/native_library_store.dart';
import '../core/plain_error.dart';
import '../core/scenes_store.dart';
import '../ui/console.dart';
import 'inline_feedback.dart';

part 'native_snapshot_steps.dart';

// The library and mixer shortcut share the same scope preview, confirmation
// and dispatch gates. The shortcut additionally binds the open surface.
mixin _SlotActions {
  NativeLibraryStore get store;
  bool get _slotContextActive => true;
  Future<NativeActionResult> _slotCommand(
      Map<String, dynamic> action, Object captured) =>
      store.nativeAction(action, captured);

  bool _currentSlot(NativeLibraryVm view,
      Map<String, dynamic> slot, String op, Object captured) {
    // The browser may have refreshed, or a private review may have expired
    // while an editor or confirmation was open.
    return _slotContextActive && store.nativeContext == captured &&
        store.nativeLibrary == view &&
        store.nativeWritable &&
        !store.nativeBusy &&
        view.connected &&
        view.supports(op) &&
        (op == 'review_slot') == (slot['needs_review'] == true) &&
        (op != 'replace' || view.replaceUnavailable == null) &&
        (op != 'set_scope' || view.hasScope(slot)) &&
        view.displaySlots.any((row) => mapEquals(row, slot));
  }

  Future<_SlotReceipt?> _slotAction(
    BuildContext context,
    NativeLibraryVm view,
    Map<String, dynamic> slot,
    String op,
    String title,
    String description, {
    String? scope,
    required Object captured,
  }) async {
    bool current() => _currentSlot(view, slot, op, captured);
    if (!current()) return null;
    final number = slot['slot'] as int;
    final warning = slot['write_warning'] as String?;
    final action = <String, dynamic>{
      'op': op,
      'slot': number,
      'scope': ?scope,
    };
    Future<_SlotReceipt> send() async =>
        (result: await _slotCommand(action, captured), action: action);
    final optional = op == 'replace' && view.allowSaveName(slot);
    if (optional || op == 'rename' ||
        (op == 'replace' && slot['require_replacement_name'] == true)) {
      final name = await _slotNameDialog(
        context,
        title: optional ? title : op == 'rename'
            ? 'Rename slot $number' : 'New name for slot $number',
        initial: slot['name'] as String? ?? '',
        limit: view.nameMaxBytes,
        message: optional ? description : null,
        confirm: optional ? 'Save' : warning == null ? 'Rename' : 'Continue',
      );
      if (name == null || !context.mounted || !current()) return null;
      if (name.isNotEmpty) action['name'] = name;
      if (optional) return send();
    }
    // Keep the original target across the name/scope editor and confirmation.
    // A warning applies to one operation on one inventory revision.
    if (warning != null || (op != 'rename' && op != 'set_scope')) {
      final label = switch (op) {
        'review_slot' => 'Review',
        'recall' => 'Recall',
        'set_scope' => 'Apply scope',
        'replace' => 'Save',
        'rename' => 'Rename',
        'delete' => 'Delete',
        _ => 'Continue',
      };
      final ok = await showConsoleConfirmation(
        context,
        title: title,
        message: warning == null || op == 'review_slot'
            ? description
            : '$warning\n\n$description',
        confirmLabel: label,
        danger: op == 'delete' || op == 'replace' ||
            (warning != null && op != 'review_slot' && op != 'recall'),
      );
      if (!ok || !context.mounted || !current()) return null;
      if (warning != null) {
        action['acknowledge_warning'] = view.warningAcknowledgement(op, number);
      }
    }
    return send();
  }

  /// An optional name travels with the save, never as a second rename.
  Future<String?> _slotNameDialog(
    BuildContext context, {
    required String title,
    required String initial,
    required int? limit,
    required String? message,
    required String confirm,
  }) {
    final optional = message != null;
    var draft = optional ? '' : initial;
    return showConsoleDialog<String>(context,
        builder: (dialog) => StatefulBuilder(builder: (context, setState) {
          final error = limit != null && utf8.encode(draft).length > limit
              ? 'Use a shorter name.'
              : draft != draft.trim() ? 'Remove spaces at the ends.'
              : RegExp(r'[\x00-\x1f\x7f-\x9f]').hasMatch(draft)
                  ? 'Remove hidden characters.' : null;
          final valid = error == null &&
              (optional || (draft.isNotEmpty && draft != initial));
          return ConsoleDialog(
            title: title,
            content: Column(mainAxisSize: MainAxisSize.min, children: [
                if (message != null) ...[
                  Text(message),
                  const SizedBox(height: AppDesign.spaceSm),
                ],
                TextFormField(
                    initialValue: draft,
                    autofocus: !optional,
                    decoration: InputDecoration(
                        labelText: optional ? 'Name (optional)' : 'Name',
                        helperText: ' ',
                        errorText: error),
                    onChanged: (value) => setState(() => draft = value)),
              ]),
            actions: consoleDialogActions(
              dialog,
              confirmLabel: confirm,
              danger: optional,
              onConfirm: valid ? () => Navigator.pop(dialog, draft) : null,
            ),
          );
        }));
  }

  Future<_SlotReceipt?> _scope(
    BuildContext context,
    NativeLibraryVm view,
    Map<String, dynamic> slot, {
    bool readOnly = false,
  }) async {
    final captured = store.nativeContext;
    final fields = view.scopeFields!;
    final draft = (slot['scope'] as String).split('');
    final result = await showConsoleDialog<String>(context,
      builder: (context) => StatefulBuilder(
        builder: (context, setState) {
          return ConsoleDialog(
            title: 'Recall scope, ${slot['slot'].toString().padLeft(2, '0')}',
            content: SizedBox(
              width: 560,
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (slot['write_warning'] case final String warning)
                      ConsoleText(warning, tone: ConsoleTextTone.warning),
                    ConsoleText(
                        '${draft.where((item) => item == '+').length}/${fields.length} enabled'
                        ' · ${readOnly ? 'Read only' : 'Future recalls'}',
                        tone: ConsoleTextTone.muted),
                    const SizedBox(height: AppDesign.spaceSm),
                    ConsoleSections(children: [
                      for (final group in fields
                          .map((field) => field['group'] as String)
                          .toSet())
                        _scopeGroup(
                            context,
                            group,
                            fields.where((f) => f['group'] == group).toList(),
                            draft,
                            readOnly ? null : setState),
                    ]),
                  ],
                ),
              ),
            ),
            actions: [
              consoleDialogCancel(context, label: readOnly ? 'Done' : 'Cancel'),
              if (!readOnly)
                ConsoleButton(label: 'Save scope', variant: ConsoleButtonVariant.primary, size: ConsoleButtonSize.regular, onPressed: draft.join() == slot['scope']
                      ? null : () => Navigator.pop(context, draft.join())),
            ],
            scrollable: false,
          );
        },
      ),
    );
    if (readOnly || result == null || !context.mounted) return null;
    return _slotAction(context, view, slot, 'set_scope',
        'Apply recall scope to slot ${slot['slot']}?',
        'This changes which settings the snapshot recalls.',
        scope: result, captured: captured);
  }

  Widget _scopeGroup(BuildContext context, String group, List<Map<String, dynamic>> fields,
      List<String> draft, StateSetter? change) {
    bool active(Map<String, dynamic> f) => draft[f['index'] as int] == '+';
    final count = fields.where(active).length;
    final all = count == fields.length;
    // The box and the name stand over those of the rows below.
    return ListTileTheme.merge(
        horizontalTitleGap: change == null ? null : 0,
        minLeadingWidth: 0,
        child: ExpansionTile(
            key: ValueKey(group),
            shape: const Border(),
            collapsedShape: const Border(),
            minTileHeight: ConsoleSectionRow.twoLinesOf(context),
            tilePadding: EdgeInsets.only(
                left: change == null ? AppDesign.spaceMd : 0,
                right: AppDesign.spaceMd),
            leading: change == null ? null : SizedBox(
                width: AppDesign.touchTarget,
                child: Checkbox(
                    semanticLabel: all ? 'Clear $group' : 'Select $group',
                    tristate: true,
                    value: count == 0 ? false : all ? true : null,
                    onChanged: (_) => change(() {
                      for (final field in fields) {
                        draft[field['index'] as int] = all ? '-' : '+';
                      }
                    }))),
            title: ConsoleText(group,
                role: ConsoleTextRole.controlLabel,
                maxLines: 1, overflow: TextOverflow.ellipsis),
            subtitle: ConsoleText('$count/${fields.length}',
                role: ConsoleTextRole.caption, tone: ConsoleTextTone.muted),
            children: [
              for (final field in fields) ...[
                const ConsoleSectionLine(),
                ConsoleCheckRow(
                    label: field['label'] as String,
                    checked: active(field),
                    icon: change != null ? null
                        : active(field) ? Icons.check : Icons.remove,
                    semanticLabel: change != null ? null
                        : '${field['label']}, '
                            '${active(field) ? 'included' : 'excluded'}',
                    onTap: change == null ? null : () => change(() {
                      final index = field['index'] as int;
                      draft[index] = draft[index] == '+' ? '-' : '+';
                    })),
              ],
            ]));
  }

  Future<_SlotReceipt?> _editSlot(BuildContext context, NativeLibraryVm view,
      Map<String, dynamic> slot, String op, Object captured,
      NativeLibraryPolicy policy) async {
    if (op == 'set_scope') return _scope(context, view, slot);
    final mixer = view.authority == 'mixer';
    final number = slot['slot'];
    final name = slot['name'];
    final named = name is String && name.trim().isNotEmpty;
    final label = named ? 'slot $number · “$name”' : 'slot $number';
    final (title, message) = switch (op) {
      'review_slot' => ('Review slot $number?', slot['review_warning'] as String),
      'recall' => ('Recall $label?', policy.recallDescription),
      'replace' => (
        named ? 'Replace $label?' : 'Save to $label?',
        policy.replaceDescription(mixer),
      ),
      'rename' => ('Rename $label?', 'Replace the current name.'),
      'delete' => ('Delete $label?', policy.deleteDescription(mixer)),
      _ => throw StateError('That snapshot action is not available.'),
    };
    final summary = op == 'recall' ? view.scopeSummary(slot) : null;
    return _slotAction(context, view, slot, op, title,
        summary == null ? message : '$summary\n\n$message',
        captured: captured);
  }
}

/// What is stored in the mixer itself, as a panel over the page.
class NativeLibraryPanel extends StatelessWidget with _SlotActions {
  @override
  final ScenesStore store;

  /// The slots that the mixer tells by itself.
  final Widget? reported;
  const NativeLibraryPanel({super.key, required this.store, this.reported});

  /// Null when the person did not go on.
  Future<NativeActionResult?> _confirm(
    BuildContext context,
    Map<String, dynamic> action,
    String title,
    String description, [
    Object? list,
  ]) async {
    final captured = list ?? store.nativeContext;
    final ok = await showConsoleConfirmation(
      context,
      title: title,
      message: description,
      confirmLabel: 'Continue',
    );
    if (!ok || !context.mounted) return null;
    return store.nativeAction(action, captured);
  }

  Future<void> _capture(BuildContext context) async {
    final captured = store.nativeContext;
    final name = await showConsoleNameDialog(context,
        title: 'Save snapshot',
        fieldLabel: 'Name',
        confirmLabel: 'Save');
    if (name != null && name.trim().isNotEmpty && context.mounted) {
      await store.nativeAction({'op': 'capture', 'name': name}, captured);
    }
  }

  /// Slot + name prompt for a provider-described bank. Bounds come from the
  /// descriptor; nothing is assumed about any particular desk.
  Future<Map<String, dynamic>?> _slotName(
    BuildContext context, {
    required String title,
    required int min,
    required int max,
    int? maxBytes,
  }) async {
    final limit = maxBytes ?? 63;
    final formKey = GlobalKey<FormState>();
    final slotCtl = TextEditingController();
    final nameCtl = TextEditingController();
    try {
      final result = await showConsoleDialog<Map<String, dynamic>>(
        context,
        builder: (context) => ConsoleDialog(
          title: title,
          content: SizedBox(
            width: 400,
            child: Form(
              key: formKey,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  TextFormField(
                    controller: slotCtl,
                    validator: (text) {
                      final slot = int.tryParse(text?.trim() ?? '');
                      return slot == null || slot < min || slot > max
                          ? 'Choose a slot from $min to $max.'
                          : null;
                    },
                    keyboardType: TextInputType.number,
                    decoration: InputDecoration(
                      labelText: 'Slot ($min-$max)',
                      hintText: '$min',
                    ),
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                  TextFormField(
                    controller: nameCtl,
                    maxLength: limit,
                    validator: (text) {
                      final name = text ?? '';
                      if (name.trim().isEmpty) return 'Enter a name.';
                      if (name.trim() != name ||
                          utf8.encode(name).length > limit ||
                          RegExp(r'[\x00-\x1f\x7f-\x9f]').hasMatch(name)) {
                        return 'Use a shorter name, without spaces at the ends.';
                      }
                      return null;
                    },
                    decoration: const InputDecoration(
                      labelText: 'Name',
                    ),
                  ),
                ],
              ),
            ),
          ),
          actions: consoleDialogActions(
            context,
            confirmLabel: 'Continue',
            onConfirm: () {
              if (formKey.currentState?.validate() != true) return;
              Navigator.pop(context, {
                'slot': int.parse(slotCtl.text.trim()),
                'name': nameCtl.text,
              });
            },
          ),
        ),
      );
      return result;
    } finally {
      slotCtl.dispose();
      nameCtl.dispose();
    }
  }

  /// Name-only prompt for provider-described rename rows.
  Future<String?> _newName(
    BuildContext context,
    String initial,
    int? maxBytes,
  ) {
    final limit = maxBytes;
    return showConsoleTextInput(
      context,
      title: 'Rename slot',
      confirmLabel: 'Rename',
      initialValue: initial,
      fieldLabel: 'Name',
      maxLength: limit,
      validate: limit == null
          ? null
          : (value) => utf8.encode(value).length > limit
              ? 'Use a shorter name.'
              : null,
    );
  }

  /// Runs work with a mixer file and tells how it ended. Nothing is told when
  /// the person closed the file dialog.
  Future<void> _file(
    BuildContext context,
    Future<String?> Function() work,
  ) async {
    String? said;
    var failed = false;
    try {
      said = await work();
    } catch (error) {
      said = plainError(error);
      failed = true;
    }
    if (said == null || !context.mounted) return;
    showConsoleFeedback(context, said, problem: failed);
  }

  Future<void> _importFile(
    BuildContext context,
    NativeArchiveDescriptor archive,
  ) => _file(context, () async {
    final file = await store.pickMixerFile();
    if (file == null || !context.mounted) return null;
    final ok = await showConsoleConfirmation(
      context,
      title: archive.importConfirmTitle,
      message:
          '“${file.name}”. ${archive.importConfirmMessage} '
          'You can put the present values back.',
      confirmLabel: 'Import',
    );
    return ok ? store.importMixerFile(file) : null;
  });

  Future<void> _putBack(
    BuildContext context,
    MixerFileBackup backup,
    String label,
  ) => _file(context, () async {
    // The one that is open now, whatever comes while this is read.
    final mixer = store.writableMixer();
    final ok = await showConsoleConfirmation(
      context,
      title: 'Put these settings back?',
      message:
          'Kept from ${backup.mixer}: $label. They replace the values on the '
          'mixer, also what was changed since.',
      confirmLabel: 'Put back',
    );
    return ok ? store.putBackMixerFile(backup, mixer) : null;
  });

  /// Integer-argument prompt driven by a provider-described copy form.
  Future<Map<String, int>?> _copyArgs(
    BuildContext context,
    NativeCopyForm form,
  ) async {
    final ctls = {
      for (final field in form.fields) field.key: TextEditingController(),
    };
    final formKey = GlobalKey<FormState>();
    int? read(NativeCopyField field, String? text) {
      final value = int.tryParse(text?.trim() ?? '');
      return value == null || value < field.min || value > field.max
          ? null
          : value;
    }

    try {
      return await showConsoleDialog<Map<String, int>>(
        context,
        builder: (context) => ConsoleDialog(
          title: form.title,
          content: Form(
            key: formKey,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final field in form.fields) ...[
                  TextFormField(
                    controller: ctls[field.key],
                    keyboardType: TextInputType.number,
                    validator: (text) => read(field, text) == null
                        ? 'Choose a number from ${field.min} to ${field.max}.'
                        : null,
                    decoration: InputDecoration(
                      labelText: '${field.label} (${field.min}-${field.max})',
                    ),
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                ],
              ],
            ),
          ),
          actions: consoleDialogActions(
            context,
            confirmLabel: form.submitLabel,
            onConfirm: () {
              if (formKey.currentState?.validate() != true) return;
              Navigator.pop(context, {
                for (final field in form.fields)
                  field.key: read(field, ctls[field.key]!.text)!,
              });
            },
          ),
        ),
      );
    } finally {
      for (final ctl in ctls.values) {
        ctl.dispose();
      }
    }
  }

  Future<void> _load(BuildContext context, {bool browse = false}) async {
    if (store.nativeBusy) return;
    final owner = store.nativeEndpoint?.owner;
    final clear = InlineFeedbackScope.clearOnSuccess(context);
    var view = store.nativeLibrary;
    if (view == null || !view.supports('refresh')) {
      final result = await store.nativeAction({'op': 'inspect'}, store.nativeContext);
      if (!context.mounted || result != NativeActionResult.confirmed ||
          !store.nativeLastConfirmed || owner != store.nativeEndpoint?.owner) {
        return;
      }
      view = store.nativeLibrary;
      if (view == null) return;
      if (!view.readOnlyRefresh) {
        clear();
        return;
      }
    }
    if (view.supports('refresh')) {
      final policy = nativeLibraryPolicy(view.guard['provider']);
      if (view.readOnlyRefresh) {
        final result = await store.nativeAction({'op': 'refresh'}, store.nativeContext);
        if (result != NativeActionResult.confirmed) return;
      } else {
        await _confirm(context, {'op': 'refresh'},
            view.refreshTitle ?? policy.refreshTitle,
            view.refreshDescription ?? policy.refreshDescription);
      }
    }
    if (!context.mounted || !store.nativeLastConfirmed ||
        owner != store.nativeEndpoint?.owner) {
      return;
    }
    clear();
    if (!browse) return;
    final refreshed = store.nativeLibrary;
    if (refreshed != null && refreshed.banks.isNotEmpty) {
      await _openBanks(context);
    } else if (refreshed != null && refreshed.displaySlots.isNotEmpty) {
      await _browse(context, refreshed);
    }
  }

  Future<void> _details(BuildContext context) async {
    final view = store.nativeLibrary;
    final status = store.nativeStatus;
    await showConsoleDialog<void>(context,
        builder: (dialog) => ConsoleDialog(
          title: view?.label ?? 'Mixer snapshots',
          content: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (view != null) ...[
                        Text(view.complete
                            ? 'The list is complete.'
                            : 'The list may not be complete.'),
                        for (final header in view.headers) Text(header),
                        const SizedBox(height: AppDesign.spaceSm),
                        Text(view.limitations),
                      ],
                      if (status != null) ...[
                        const SizedBox(height: AppDesign.spaceSm),
                        Text(store.nativeLastConfirmed
                            ? status
                            : '${plainError(status, fallback: 'The list was not read.')} Refresh to read the list again.'),
                      ],
                    ]),
          actions: [
                  ConsoleButton(label: 'Done', variant: ConsoleButtonVariant.quiet, size: ConsoleButtonSize.regular, onPressed: () => Navigator.pop(dialog)),
                ],
        ));
  }

  Future<void> _browse(BuildContext context, NativeLibraryVm view) async {
    final owner = store.nativeEndpoint?.owner;
    final clear = InlineFeedbackScope.clearOnSuccess(context);
    var captured = store.nativeContext;
    final policy = nativeLibraryPolicy(view.guard['provider']);

    bool sameOwner() => context.mounted && owner != null &&
        !store.nativeBusy && owner == store.nativeEndpoint?.owner;

    NativeLibraryVm? current() {
      if (!sameOwner()) return null;
      final active = store.nativeLibrary;
      if (active == view && captured == store.nativeContext) return view;
      // Expiry strips the private scope from the very same public inventory.
      // A different revision, owner or fresh approval must never be adopted.
      if (active != null && view.reviewLifetimeMs != null &&
          active.reviewLifetimeMs == null && identical(active.guard, view.guard)) {
        captured = store.nativeContext;
        view = active;
        return view;
      }
      return null;
    }

    NativeLibraryVm? receive(NativeActionResult result) {
      if (result != NativeActionResult.confirmed || !sameOwner() ||
          !store.nativeLastConfirmed) {
        return null;
      }
      final next = store.nativeLibrary;
      if (next == null || !next.connected || next.authority != view.authority ||
          next.guard['generation'] != view.guard['generation'] ||
          next.guard['provider'] != view.guard['provider']) {
        return null;
      }
      clear();
      captured = store.nativeContext;
      view = next;
      return next;
    }

    Future<NativeLibraryVm?> refresh() async {
      if (current() == null || !view.readOnlyRefresh) return null;
      return receive(await store.nativeAction({'op': 'refresh'}, captured));
    }

    Future<void> preview(Map<String, dynamic> row) async {
      // Only ordinary rows in the captured inventory. An explicit private
      // review is never a source for this read-only path.
      if (!context.mounted || !view.connected || store.nativeBusy ||
          store.nativeWritable || view != store.nativeLibrary ||
          captured != store.nativeContext || !view.slots.contains(row) ||
          row['write_warning'] != null || !view.hasScope(row)) {
        return;
      }
      await _scope(context, view, row, readOnly: true);
    }

    Future<_SlotUpdate?> edit(Map<String, dynamic> slot, String op) async {
      final before = view;
      if (!context.mounted) return null;
      final active = current();
      if (active == null) return null;
      if (active != before) return (view: active, notice: 'Review expired');
      if (!_currentSlot(before, slot, op, captured)) return null;
      final reply = await _editSlot(context, before, slot, op, captured, policy);
      if (!context.mounted) return null;
      if (reply == null) {
        final retained = current();
        if (retained == null) return null;
        return (view: retained, notice: retained == before ? null : 'Review expired');
      }
      final next = receive(reply.result);
      if (next == null) return null;
      final number = slot['slot'];
      final updated = next.displaySlots.where((r) => r['slot'] == number).firstOrNull;
      final restricted = slot['write_warning'] != null;
      // The engine checks restricted writes privately. Expect a newer
      // inventory with the same selection and no surviving write permit.
      if (restricted && ((next.guard['revision'] as int) <=
          (before.guard['revision'] as int) ||
          next.guard['last_slot'] != before.guard['last_slot'])) {
        return null;
      }
      // Private names and scopes are never copied into public rows or notices.
      final verified = switch (op) {
        'review_slot' => restricted && updated != null &&
            updated['write_warning'] != null && updated['needs_review'] == false &&
            next.hasScope(updated),
        'rename' => updated != null && !restricted &&
            updated['name'] == reply.action['name'],
        'set_scope' => updated != null && (restricted
            ? updated['needs_review'] == true && !updated.containsKey('scope')
            : updated['scope'] == reply.action['scope']),
        _ => true,
      };
      if (!verified) return null;
      final id = number.toString().padLeft(2, '0');
      final notice = switch (op) {
        'review_slot' => 'Reviewed · $id',
        'rename' => 'Renamed · $id',
        'set_scope' => 'Scope saved · $id',
        _ => null,
      };
      return (view: next, notice: notice);
    }

    final invalid = await showConsoleDialog<bool>(context,
        builder: (_) => _SlotBrowser(
            view: view,
            policy: policy,
            writable: () => store.nativeWritable,
            current: current,
            edit: edit,
            preview: preview,
            refresh: refresh));
    if (invalid == true && context.mounted && store.nativeLastConfirmed) {
      InlineFeedbackScope.show(context, 'Refresh snapshots.');
    }
  }

  String? _summary(NativeLibraryVm? view) {
    if (view == null) return null;
    final current = view.guard['current'];
    final last = current ?? view.guard['last_slot'];
    if (last is int && view.connected && store.nativeEndpoint != null) {
      final row = view.displaySlots.where((r) => r['slot'] == last).firstOrNull;
      if (row != null) {
        final label = current != null ? 'Current' : 'Last';
        final number = last.toString().padLeft(2, '0');
        final name = row['write_warning'] == null ? row['name'] as String? : null;
        return '$label $number${name == null || name.trim().isEmpty ? '' : ' · $name'}';
      }
    }
    return view.capacity == 1 ? '1 slot' : '${view.capacity} slots';
  }

  @override
  Widget build(BuildContext context) => InlineFeedbackScope(builder: _build);

  Widget _build(BuildContext context) {
    final view = store.nativeLibrary;
    final busy = store.nativeBusy;
    final hasSlots = view?.displaySlots.isNotEmpty == true;
    final hasBanks = view?.banks.isNotEmpty == true;
    final issue = !busy && store.nativeStatus != null &&
        !store.nativeLastConfirmed;
    final summary = issue
        ? store.nativeNotice ?? 'Check details'
        : _summary(view);
    final title = view?.label ?? 'Mixer snapshots';
    // What cannot be done now says why.
    ConsoleMoreAction action(String label, IconData icon, VoidCallback? run,
            [String reason = '']) =>
        ConsoleMoreAction(
          label,
          icon,
          (_) => store.nativeBusy || run == null
              ? showConsoleFeedback(
                  context,
                  store.nativeBusy ? 'Wait until this is done' : reason,
                  problem: true,
                )
              : run(),
        );
    return ConsoleToolPanel(
      title: title,
      busy: busy,
      header: ConsolePanelHeading(
        title,
        more: [
          if (view != null)
            for (final offer in _actions(context, view))
              action(offer.label, offer.icon, offer.run, 'No free place'),
          if (view != null || issue)
            action('Details', Icons.info_outline, () => _details(context)),
        ],
      ),
      keys: [
        ConsoleKey(
          label: busy ? 'Cancel' : 'Refresh',
          semanticLabel: busy ? 'Cancel waiting' : 'Refresh snapshots',
          icon: busy ? Icons.close : Icons.refresh,
          expand: true,
          onPressed: busy ? store.cancelNativeAction : () => _load(context),
        ),
      ],
      children: [
        ConsoleSections(
          children: [
            ConsoleLinkRow(
              label: summary ?? 'Show snapshots',
              icon: issue ? Icons.warning_amber_rounded : null,
              onPressed: busy
                  ? null
                  : (_) => hasBanks
                        ? _openBanks(context)
                        : hasSlots
                        ? _browse(context, view!)
                        : _load(context, browse: true),
            ),
          ],
        ),
        if (reported case final reported?)
          Flexible(child: SingleChildScrollView(child: reported)),
      ],
    );
  }

  /// What this mixer offers beside its list.
  List<({String label, IconData icon, VoidCallback? run})> _actions(
    BuildContext context,
    NativeLibraryVm view,
  ) {
    final writable = view.connected && store.nativeWritable;
    VoidCallback direct(String op) =>
        () => store.nativeAction({'op': op}, store.nativeContext);
    return [
      if (writable && view.supports('store'))
        (
          label: 'Save snapshot',
          icon: Icons.add,
          run: view.slots.length < view.capacity
              ? () => _confirm(
                  context,
                  {'op': 'store'},
                  'Save a new snapshot?',
                  'The mixer saves its current settings in the next free place. Rename it afterwards. Not every edit or safe may be included.',
                )
              : null,
        ),
      if (writable && view.supports('capture'))
        (
          label: 'Save snapshot',
          icon: Icons.add,
          run: () => _capture(context),
        ),
      if (writable && view.supports('recall') && view.banks.isEmpty)
        if (view.guard['default_slot'] case final Object slot)
          (
            label: 'Recall Default',
            icon: Icons.restart_alt,
            run: () => _confirm(
              context,
              {'op': 'recall', 'slot': slot},
              'Recall Default?',
              'This resets the mixer to its default snapshot. Levels, routing and processing can change, also on channels in safe.',
            ),
          ),
      if (view.supports('read_show'))
        (
          label: 'Check current show',
          icon: Icons.fact_check_outlined,
          run: direct('read_show'),
        ),
      if (store.nativeWritable && view.supports('export_file'))
        (
          label: 'Save show file',
          icon: Icons.save_alt,
          run: () async {
            final read = await _confirm(
              context,
              {'op': 'export_file'},
              'Save the show file?',
              'The stored show is copied from the mixer to this device. Unsaved edits are not in it, and an exact restore is not confirmed.',
            );
            if (read == NativeActionResult.confirmed) {
              await store.exportNativeFile();
            }
          },
        ),
      if (store.nativeWritable && view.supports('inspect_file'))
        (
          label: 'Open show file',
          icon: Icons.folder_open_outlined,
          run: store.importNativeFile,
        ),
      if (store.hasNativeFile)
        (
          label: 'Save file copy',
          icon: Icons.file_copy_outlined,
          run: store.exportNativeFile,
        ),
    ];
  }

  /// The banks of a mixer that keeps several kinds of entries.
  Future<void> _openBanks(BuildContext context) => showConsoleDialog<void>(
    context,
    builder: (dialog) => ListenableBuilder(
      listenable: store,
      builder: (dialog, _) {
        final view = store.nativeLibrary;
        // What an entry offers is for the list it was tapped in, also after a
        // name was asked for.
        final captured = store.nativeContext;
        final issue = !store.nativeBusy && !store.nativeLastConfirmed
            ? store.nativeNotice ??
                  switch (store.nativeStatus) {
                    final status? => plainError(status),
                    null => null,
                  }
            : null;
        return ConsoleDialog(
          title: view?.label ?? 'Mixer snapshots',
          scrollable: false,
          content: SizedBox(
            width: 520,
            height: MediaQuery.sizeOf(dialog).height * .6,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ConsoleBusyBar(busy: store.nativeBusy),
                ConsoleStatusLine(issue, tone: ConsoleTextTone.danger),
                Expanded(
                  child: view == null || view.banks.isEmpty
                      ? Center(
                          child: ConsoleText(
                            store.nativeBusy
                                ? 'Reading the mixer…'
                                : 'The list is no longer available. Close and refresh.',
                            tone: ConsoleTextTone.muted,
                          ),
                        )
                      : SingleChildScrollView(
                          child: _DescriptorBanks(
                            view: view,
                            writable: store.nativeWritable,
                            enabled: !store.nativeBusy,
                            onAction: (action) => store.nativeAction(
                              action,
                              captured,
                            ),
                            onConfirm: (action, title, message) => _confirm(
                              dialog,
                              action,
                              title,
                              message,
                              captured,
                            ),
                            onNewName: (initial, maxBytes) =>
                                _newName(dialog, initial, maxBytes),
                            onSlotName: (title, min, max, maxBytes) => _slotName(
                              dialog,
                              title: title,
                              min: min,
                              max: max,
                              maxBytes: maxBytes,
                            ),
                            onCopy: (form) => _copyArgs(dialog, form),
                            backups: store.mixerFileBackups,
                            onExport: (kind, slot) => _file(
                              context,
                              () => store.exportMixerFile(kind, slot: slot),
                            ),
                            onImport: (archive) =>
                                _importFile(context, archive),
                            onPutBack: (backup, label) =>
                                _putBack(context, backup, label),
                          ),
                        ),
                ),
              ],
            ),
          ),
          actions: [
            ConsoleButton(
              label: 'Close',
              size: ConsoleButtonSize.regular,
              onPressed: () => Navigator.pop(dialog),
            ),
          ],
        );
      },
    ),
  );
}

typedef _SlotReceipt = ({NativeActionResult result, Map<String, dynamic> action});
typedef _SlotUpdate = ({NativeLibraryVm view, String? notice});

class _SlotBrowser extends StatefulWidget {
  const _SlotBrowser({
    required this.view, required this.policy, required this.writable,
    required this.preview, required this.refresh,
    required this.current, required this.edit});
  final NativeLibraryVm? Function() current;
  final Future<_SlotUpdate?> Function(Map<String, dynamic>, String) edit;
  final Future<void> Function(Map<String, dynamic> row) preview;
  final NativeLibraryVm view;
  final NativeLibraryPolicy policy;
  final bool Function() writable;
  final Future<NativeLibraryVm?> Function() refresh;

  @override
  State<_SlotBrowser> createState() => _SlotBrowserState();
}

class _SlotBrowserState extends State<_SlotBrowser> {
  String _query = '';
  late NativeLibraryVm _view = widget.view;
  bool _busy = false;
  String? _notice;

  void _invalidate() {
    // A response can land during the dialog's exit animation.
    if (mounted && ModalRoute.of(context)?.isCurrent == true) {
      Navigator.pop(context, true);
    }
  }

  // A missing name says nothing about the contents. Preserve the provider's
  // order, keep the current and restricted rows visible, and never infer a
  // range from capacity. A search always returns individual slots.
  List<List<Map<String, dynamic>>> _displayRows() {
    final last = _view.guard['current'] ?? _view.guard['last_slot'];
    final result = <List<Map<String, dynamic>>>[];
    var run = <Map<String, dynamic>>[];
    void flush() {
      if (run.length >= 4) {
        result.add(run);
      } else {
        for (final row in run) {
          result.add([row]);
        }
      }
      run = [];
    }

    for (final row in _view.displaySlots) {
      final number = row['slot'] as int;
      final name = row['name'] as String?;
      if (_query.isNotEmpty) {
        final label = "${number.toString().padLeft(2, '0')} ${name ?? ''}";
        if (label.toLowerCase().contains(_query)) result.add([row]);
        continue;
      }
      if (name == null || name.trim().isNotEmpty || number == last ||
          row['write_warning'] != null || row['needs_review'] != null) {
        flush();
        result.add([row]);
      } else {
        if (run.isNotEmpty && run.last['slot'] != number - 1) flush();
        run.add(row);
      }
    }
    flush();
    return result;
  }

  Future<void> _refresh() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _notice = null;
    });
    final next = await widget.refresh();
    if (!mounted) return;
    if (next == null) {
      _invalidate();
      return;
    }
    setState(() {
      _view = next;
      _busy = false;
    });
  }

  /// What can be done with the slot in [row], by operation.
  Map<String, String> _entries(NativeLibraryVm view, Map<String, dynamic> row) =>
      {
        if (view.supports('recall')) 'recall': 'Recall',
        if (view.supports('replace') && view.replaceUnavailable == null)
          'replace': widget.policy.replaceLabel,
        if (view.supports('set_scope') && view.hasScope(row))
          'set_scope': 'Recall scope',
        if (view.supports('rename')) 'rename': 'Rename',
        if (view.supports('delete')) 'delete': 'Delete',
      };

  bool _acts(NativeLibraryVm view, Map<String, dynamic> row) =>
      row['needs_review'] == true || _entries(view, row).isNotEmpty;

  Future<void> _choose(BuildContext anchor, Map<String, dynamic> row) async {
    final view = _view;
    if (_busy) return;
    final active = widget.current();
    if (active == null || !widget.writable()) {
      _invalidate();
      return;
    }
    if (active != view) {
      setState(() {
        _view = active;
        _notice = 'Review expired';
      });
      return;
    }
    final number = row['slot'];
    final entries = _entries(view, row);
    if (!_acts(view, row)) return;
    final action = row['needs_review'] == true
        ? 'review_slot'
        : await showAnchoredMenu<String>(anchor, [
            if (view.unnamedWarning(row) case final warning?)
              PopupMenuItem(
                  enabled: false,
                  child: Text('Slot $number · $warning',
                      style: TextStyle(color: ConsolePalette.of(anchor).amber))),
            for (final entry in entries.entries)
              PopupMenuItem(
                  value: entry.key,
                  child: Text(entry.value,
                      style: entry.key == 'delete'
                          ? TextStyle(color: ConsolePalette.of(anchor).readable(ConsolePalette.of(anchor).mute))
                          : null)),
          ]);
    if (!mounted || action == null || number == null) return;
    // Keep the search, expanded ranges and scroll position behind the
    // editor. Only its own confirmed receipt can advance this browser.
    setState(() {
      _busy = true;
      _notice = null;
    });
    final next = await widget.edit(row, action);
    if (!mounted) return;
    if (next == null) {
      _invalidate();
      return;
    }
    setState(() {
      _view = next.view;
      _notice = next.notice;
      _busy = false;
    });
  }

  Widget _unnamedSlots(
    BuildContext context,
    List<Map<String, dynamic>> rows,
    bool writable,
  ) {
    final palette = ConsolePalette.of(context);
    final range = "${rows.first['slot']}–${rows.last['slot']}";
    return ExpansionTile(
      key: ValueKey(range),
      shape: const Border(),
      collapsedShape: const Border(),
      tilePadding: const EdgeInsets.only(right: AppDesign.spaceSm),
      childrenPadding: const EdgeInsets.only(
          bottom: AppDesign.spaceSm, right: AppDesign.spaceSm),
      minTileHeight: ConsoleSectionRow.heightOf(context),
      title: Text('Unnamed · $range',
          style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: palette.mutedText)),
      children: [
        _SlotNumbers(
          count: rows.length,
          builder: (anchor, index) {
            final row = rows[index];
            final number = row['slot'];
            final preview = !writable && _view.connected && _view.hasScope(row);
            final acts = writable && _acts(_view, row);
            final enabled = !_busy && (acts || preview);
            return Semantics(
              button: true,
              enabled: enabled,
              label: 'Unnamed slot $number',
              child: InkWell(
                onTap: !enabled ? null : acts
                    ? () => _choose(anchor, row)
                    : () => widget.preview(row),
                child: Center(
                  child: ExcludeSemantics(
                    child: Text('$number'.padLeft(2, '0'),
                        style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: enabled ? palette.text : palette.mutedText)),
                  ),
                ),
              ),
            );
          },
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final view = _view;
    final writable = view.connected && widget.writable();
    final palette = ConsolePalette.of(context);
    final rows = _displayRows();
    return Dialog(
        insetPadding: const EdgeInsets.all(AppDesign.spaceLg),
        child: Semantics(
            namesRoute: true,
            explicitChildNodes: true,
            label: view.label,
            child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 460, maxHeight: 600),
            child: Padding(
                // The icons at the right end bring space of their own.
                padding: const EdgeInsets.fromLTRB(
                    AppDesign.spaceMd,
                    AppDesign.spaceXs,
                    AppDesign.spaceMd - AppDesign.keyAir,
                    AppDesign.spaceMd),
                child: Column(mainAxisSize: MainAxisSize.min, children: [
                  Row(children: [
                    Expanded(child: Semantics(
                        liveRegion: _notice != null,
                        child: ConsoleShrink(child: Text(_notice ?? view.label, maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(context).textTheme.titleMedium)))),
                    if (view.readOnlyRefresh)
                      ConsoleIconButton(label: 'Refresh snapshots', onPressed: _busy ? null : _refresh, child: const Icon(Icons.refresh)),
                    ConsoleIconButton(label: 'Close', onPressed: () => Navigator.pop(context), child: const Icon(Icons.close)),
                  ]),
                  if (view.displaySlots.length > 8)
                    Padding(
                        padding: const EdgeInsets.only(
                            right: AppDesign.keyAir,
                            bottom: AppDesign.spaceSm),
                        child: TextField(
                          onChanged: (value) => setState(
                              () => _query = value.trim().toLowerCase()),
                          decoration: const InputDecoration(
                              prefixIcon: ConsoleSearchIcon(),
                              hintText: 'Name or slot',
                              isDense: true),
                        )),
                  SizedBox(height: 2, child: _busy
                      ? const LinearProgressIndicator(minHeight: 2) : null),
                  if (rows.isEmpty)
                    Padding(padding: const EdgeInsets.all(AppDesign.spaceLg),
                        child: Text(_query.isNotEmpty ? 'No matches'
                            : view.complete ? 'No snapshots' : 'No slots reported')),
                  Flexible(
                      child: ConsoleMoreBelow(child: ListView.builder(
                          shrinkWrap: true,
                          itemCount: rows.length,
                          itemBuilder: (_, index) => Builder(builder: (anchor) {
                            final items = rows[index];
                            if (items.length > 1) {
                              return _unnamedSlots(anchor, items, writable);
                            }
                            final row = items.single;
                            final number = row['slot'];
                            final protected = row['write_warning'] != null;
                            final preview = view.connected && !writable &&
                                !protected && view.hasScope(row);
                            final acts = writable && _acts(view, row);
                            final name = row['name'] as String?;
                            final last = (view.guard['current'] ??
                                view.guard['last_slot']) == number;
                            final title = protected
                                ? writable && row['needs_review'] == true
                                    ? 'Review slot' : 'Protected slot'
                                : name == null || name.trim().isEmpty
                                    ? 'Unnamed' : name;
                            return InkWell(
                                onTap: _busy ? null
                                    : acts ? () => _choose(anchor, row)
                                    : preview ? () => widget.preview(row) : null,
                                child: SizedBox(
                                    height: ConsoleSectionRow.heightOf(context),
                                    child: Row(children: [
                                      SizedBox(
                                          width: MediaQuery.textScalerOf(context)
                                              .scale(AppDesign.touchTarget),
                                          child: Text('$number'.padLeft(2, '0'),
                                              maxLines: 1,
                                              style: TextStyle(color: palette.mutedText))),
                                      Expanded(child: ConsoleShrink(child: Text(title, maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                              color: protected ? palette.amber :
                                                  name?.isNotEmpty == true
                                                      ? palette.text : palette.mutedText)))),
                                      if (last)
                                        Icon(Icons.check, color: palette.accent,
                                            semanticLabel: 'Last loaded or saved',
                                            size: AppDesign.iconSize),
                                      if (acts || preview)
                                        Padding(padding: const EdgeInsets.symmetric(
                                                horizontal: AppDesign.keyAir),
                                            child: Icon(preview ? Icons.chevron_right : Icons.more_horiz,
                                                semanticLabel: preview ? 'View scope' : 'Actions',
                                                color: palette.mutedText,
                                                size: AppDesign.iconSize)),
                                    ])));
                          })))),
                ])))));
  }
}

class _SlotNumbers extends StatefulWidget {
  const _SlotNumbers({required this.count, required this.builder});
  final int count;
  final IndexedWidgetBuilder builder;

  @override
  State<_SlotNumbers> createState() => _SlotNumbersState();
}

class _SlotNumbersState extends State<_SlotNumbers> {
  final _scroll = ScrollController();

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.textScalerOf(context).scale(15);
    final extent = (size * 3.4).clamp(AppDesign.touchTarget, double.infinity);
    return Material(
      color: ConsolePalette.of(context).chip,
      borderRadius: AppDesign.radius,
      clipBehavior: Clip.antiAlias,
      child: SizedBox(
        height: (size * 1.6).clamp(AppDesign.touchTarget, double.infinity) + 6,
        child: Scrollbar(
          controller: _scroll,
          thumbVisibility: true,
          child: ListView.builder(
            controller: _scroll,
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.only(bottom: 6),
            itemCount: widget.count,
            itemExtent: extent,
            // Menus need the tapped number's box, not the sliver context.
            itemBuilder: (_, index) =>
                Builder(builder: (anchor) => widget.builder(anchor, index)),
          ),
        ),
      ),
    );
  }
}

/// Provider-described desk banks: slot ranges, row labels, operation ids and
/// argument contracts all come from the descriptor. Slot numbers are shown
/// verbatim and never remapped to OpenFader local scenes; exported files are
/// OpenFader files, never desk USB images.
class _DescriptorBanks extends StatelessWidget {
  final NativeLibraryVm view;

  /// Whether this device may change the banks. [enabled] says whether it can
  /// at the moment.
  final bool writable, enabled;
  final Future<void> Function(Map<String, dynamic> action) onAction;
  final Future<void> Function(
    Map<String, dynamic> action,
    String title,
    String message,
  )
  onConfirm;
  final Future<String?> Function(String initial, int? maxBytes) onNewName;
  final Future<Map<String, dynamic>?> Function(
      String title, int min, int max, int? maxBytes) onSlotName;
  final Future<Map<String, int>?> Function(NativeCopyForm form) onCopy;
  final List<MixerFileBackup> backups;
  final Future<void> Function(NativeArchiveKind kind, int? slot) onExport;
  final Future<void> Function(NativeArchiveDescriptor archive) onImport;
  final Future<void> Function(MixerFileBackup backup, String label) onPutBack;

  const _DescriptorBanks({
    required this.view,
    required this.writable,
    required this.enabled,
    required this.onAction,
    required this.onConfirm,
    required this.onNewName,
    required this.onSlotName,
    required this.onCopy,
    required this.backups,
    required this.onExport,
    required this.onImport,
    required this.onPutBack,
  });

  String _fill(
    String template, {
    Object? slot,
    Object? name,
    String? bank,
  }) {
    return template
        .replaceAll('{slot}', '${slot ?? ''}')
        .replaceAll('{name}', '${name ?? ''}')
        .replaceAll('{bank}', bank ?? '')
        .replaceAll('{number}', '${slot ?? ''}');
  }

  /// The strip that [action] applies to. Null if it needs one and none was
  /// chosen.
  Future<({Map<String, int> args, String? label})?> _target(
    BuildContext anchor,
    NativeBankDescriptor bank,
    NativeBankAction action,
  ) async {
    final arg = action.targetArg;
    if (arg == null) return (args: const <String, int>{}, label: null);
    final target = await showAnchoredMenu<NativeBankTarget>(anchor, [
      for (final target in bank.targets)
        PopupMenuItem(value: target, child: Text(target.label)),
    ]);
    if (target == null) return null;
    return (args: {arg: target.value}, label: target.label);
  }

  Future<void> _save(
    BuildContext context,
    NativeBankDescriptor bank,
    NativeBankAction save,
  ) async {
    final source = await _target(context, bank, save);
    if (source == null || !context.mounted) return;
    final input = await onSlotName(
      save.promptTitle ?? 'Save ${bank.title}',
      bank.slotMin,
      bank.slotMax,
      view.nameMaxBytes,
    );
    if (input == null || !context.mounted) return;
    final action = {
      'op': save.op,
      if (bank.bank != null) 'bank': bank.bank,
      'slot': input['slot'],
      'name': input['name'],
      ...source.args,
    };
    final stored = bank.rows
        .where((row) => row[bank.rowKey] == input['slot'])
        .firstOrNull;
    if (stored == null) return onAction(action);
    final name = stored['name'] as String;
    await onConfirm(
      action,
      name.isEmpty
          ? 'Replace slot ${input['slot']}?'
          : 'Replace slot ${input['slot']}, “$name”?',
      'What is stored there is lost.',
    );
  }

  Future<void> _rename(
    BuildContext context,
    NativeBankDescriptor bank,
    NativeBankAction rename,
    Map<String, dynamic> row,
  ) async {
    final key = bank.rowKey == 'position' ? 'position' : 'slot';
    final name = await onNewName(
        (row['name'] ?? '') as String, view.nameMaxBytes);
    if (name == null || !context.mounted) return;
    await onAction({
      'op': rename.op,
      if (bank.bank != null) 'bank': bank.bank,
      key: row[bank.rowKey],
      'name': name,
    });
  }

  @override
  Widget build(BuildContext context) {
    final ready = enabled && view.connected && view.complete;
    Widget btn(String label, VoidCallback? onPressed) => ConsoleKey(
      label: label,
      expand: true,
      horizontalPadding: AppDesign.spaceSm,
      onPressed: onPressed,
      unavailableReason: !enabled
          ? 'Wait until this is done'
          : 'Refresh the list first',
    );
    VoidCallback? guard(VoidCallback fn) => ready ? fn : null;

    String rowLabel(NativeBankDescriptor bank, Map<String, dynamic> row) {
      final name = (row['name'] as String).isEmpty ? '(unnamed)' : row['name'];
      final prefix = bank.bank == null ? '' : '${bank.bank} ';
      if (bank.rowKey == 'position') {
        return '$prefix${row['position']}, №${row['number']}, $name';
      }
      return '$prefix${row['slot']}, $name';
    }

    List<_RowAction> rowActions(
      NativeBankDescriptor bank,
      Map<String, dynamic> row,
    ) {
      final key = bank.rowKey == 'position' ? 'position' : 'slot';
      final id = row[bank.rowKey] as Object;
      final name = row['name'];
      String fill(String? template, String fallback) => template == null
          ? fallback
          : _fill(template, slot: id, name: name, bank: bank.bank);
      _RowAction confirmed(String label, NativeBankAction action) => (
        label: label,
        run: (anchor) async {
          final target = await _target(anchor, bank, action);
          if (target == null || !anchor.mounted) return;
          String filled(String? template, String fallback) =>
              fill(template, fallback)
                  .replaceAll('{target}', target.label ?? '');
          await onConfirm(
            {
              'op': action.op,
              if (bank.bank != null) 'bank': bank.bank,
              key: id,
              ...target.args,
            },
            filled(action.confirmTitle, '$label?'),
            filled(action.confirmMessage, 'Apply this change on the mixer?'),
          );
        },
      );
      final recall = bank.recall;
      final rename = bank.rename;
      final delete = bank.delete;
      return [
        if (writable && recall != null && view.supports(recall.op))
          confirmed('Recall', recall),
        if (writable && rename != null && view.supports(rename.op))
          (
            label: 'Rename',
            run: (anchor) => _rename(anchor, bank, rename, row),
          ),
        if (writable && delete != null && view.supports(delete.op))
          confirmed('Delete', delete),
      ];
    }

    final archive = view.archive;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        if (view.banksNote case final note?)
          ConsoleText(
            note,
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        for (final bank in view.banks)
          ConsoleGroup(
            title: bank.title,
            note: switch (bank.rows.length) {
              0 => 'Empty',
              1 => '1 entry',
              final count => '$count entries',
            },
            children: [
              if (writable &&
                  ((bank.save != null && view.supports(bank.save!.op)) ||
                      (bank.add != null && view.supports(bank.add!.op))))
                ConsoleKeys(
                  fill: true,
                  children: [
                    if (bank.save != null && view.supports(bank.save!.op))
                      Builder(
                        builder: (anchor) => btn(
                          'Save',
                          guard(() => _save(anchor, bank, bank.save!)),
                        ),
                      ),
                    if (bank.add != null && view.supports(bank.add!.op))
                      btn(
                        'Add',
                        guard(() async {
                          final add = bank.add!;
                          final input = await onSlotName(
                            add.promptTitle ?? 'Add ${bank.title}',
                            bank.slotMin,
                            bank.slotMax,
                            view.nameMaxBytes,
                          );
                          if (input == null || !context.mounted) return;
                          await onAction({
                            'op': add.op,
                            if (bank.bank != null) 'bank': bank.bank,
                            add.numberArg ?? 'number': input['slot'],
                            'name': input['name'],
                          });
                        }),
                      ),
                  ],
                ),
              if (bank.rows.isNotEmpty)
                ConsoleSectionColumn(
                  children: [
                    for (final row in bank.rows)
                      _BankRow(
                        label: rowLabel(bank, row),
                        actions: rowActions(bank, row),
                        enabled: ready,
                      ),
                  ],
                ),
            ],
          ),
        if (writable &&
            view.copyForms.any((form) => view.supports(form.op)))
          ConsoleKeys(
            fill: true,
            children: [
              for (final form in view.copyForms)
                if (view.supports(form.op))
                  btn(
                    form.title,
                    guard(() async {
                      final args = await onCopy(form);
                      if (args == null || !context.mounted) return;
                      final action = {'op': form.op, ...args};
                      final destination = form.destination;
                      Map<String, dynamic>? occupied;
                      var target = 0;
                      if (destination != null) {
                        final value = args[destination.field];
                        if (value != null) {
                          target = value + destination.offset;
                          final bank = view.banks
                              .where((bank) => bank.id == destination.bank)
                              .firstOrNull;
                          if (bank != null) {
                            final key = bank.rowKey;
                            occupied = bank.rows
                                .where((row) => row[key] == target)
                                .firstOrNull;
                          }
                        }
                      }
                      if (destination != null && occupied != null) {
                        final stored = occupied;
                        String fill(String template) => template
                            .replaceAll('{slot}', '$target')
                            .replaceAll(
                              '{name}',
                              (stored['name'] as String?) ?? '',
                            )
                            .replaceAll(
                              '{dst}',
                              '${args[destination.field] ?? ''}',
                            );
                        await onConfirm(
                          action,
                          fill(destination.confirmTitle),
                          fill(destination.confirmMessage),
                        );
                        return;
                      }
                      await onAction(action);
                    }),
                  ),
            ],
          ),
        // Reading all settings needs the same right as changing them.
        if (writable && archive != null)
          ConsoleGroup(
            title: 'Files',
            note: 'These are OpenFader files, not mixer USB files.',
            children: [
              ConsoleKeys(
                fill: true,
                children: [
                  for (final kind in archive.kinds)
                    btn(
                      'Export ${kind.label}',
                      guard(() async {
                        int? slot;
                        if (kind.slotMin case final min?) {
                          final input = await onCopy(
                            NativeCopyForm(
                              id: kind.id,
                              op: archive.exportOp,
                              title: 'Export ${kind.label}',
                              submitLabel: 'Export',
                              fields: [
                                NativeCopyField(
                                  key: 'slot',
                                  label: 'Slot',
                                  min: min,
                                  max: kind.slotMax!,
                                ),
                              ],
                            ),
                          );
                          if (input == null) return;
                          slot = input['slot'];
                        }
                        await onExport(kind, slot);
                      }),
                    ),
                  btn('Import a file', guard(() => onImport(archive))),
                ],
              ),
              if (backups.isNotEmpty)
                ConsoleSectionColumn(
                  children: [
                    for (final backup in backups)
                      _BankRow(
                        label: _backupLabel(context, backup),
                        actions: [
                          (
                            label: 'Put back',
                            run: (_) => onPutBack(
                              backup,
                              _backupLabel(context, backup),
                            ),
                          ),
                        ],
                        enabled: ready,
                      ),
                  ],
                ),
            ],
          ),
      ],
    );
  }

  String _backupLabel(BuildContext context, MixerFileBackup backup) {
    final words = MaterialLocalizations.of(context);
    final time = words.formatTimeOfDay(
      TimeOfDay.fromDateTime(backup.at),
      alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
    );
    final day = DateUtils.isSameDay(backup.at, DateTime.now())
        ? 'Today'
        : words.formatShortMonthDay(backup.at);
    final file = backup.file;
    return '$day $time, before '
        '${file == null ? 'putting back' : 'importing $file'}';
  }
}

/// It runs beside the entry that was tapped.
typedef _RowAction = ({String label, void Function(BuildContext anchor) run});

/// One entry of a bank. A tap offers what can be done with it.
class _BankRow extends StatelessWidget {
  final String label;
  final List<_RowAction> actions;
  final bool enabled;
  const _BankRow({
    required this.label,
    required this.actions,
    required this.enabled,
  });

  Future<void> _choose(BuildContext anchor) async {
    final index = await showAnchoredMenu<int>(anchor, [
      for (final (index, action) in actions.indexed)
        PopupMenuItem(value: index, child: Text(action.label)),
    ]);
    if (index != null && anchor.mounted) actions[index].run(anchor);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final acts = actions.isNotEmpty;
    return Semantics(
      button: acts,
      enabled: acts ? enabled : null,
      child: InkWell(
        onTap: acts && enabled ? () => _choose(context) : null,
        child: SizedBox(
          height: ConsoleSectionRow.heightOf(context),
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(
                child: ConsoleText(
                  label,
                  role: ConsoleTextRole.controlLabel,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (acts)
                Icon(
                  Icons.more_horiz,
                  semanticLabel: 'Actions',
                  color: enabled ? p.mutedText : p.disabledText,
                  size: AppDesign.iconSize,
                ),
            ],
          ),
        ),
      ),
    );
  }
}
