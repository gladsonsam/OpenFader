import 'package:material_ui/material_ui.dart';

import '../core/setup_action.dart';
import '../ui/console.dart';

/// Read, review, then confirm one setup action. [values] skips the fields of
/// an action whose choice was made before opening the dialog.
Future<void> showSetupAction(
  BuildContext context,
  SetupActionStore store,
  SetupAction action, {
  Map<String, String> values = const {},
}) => showConsoleDialog<void>(
  context,
  barrierDismissible: false,
  builder: (_) => _SetupActionDialog(store, action, values),
);

class _SetupActionDialog extends StatefulWidget {
  final SetupActionStore store;
  final SetupAction action;
  final Map<String, String> values;
  const _SetupActionDialog(this.store, this.action, this.values);

  @override
  State<_SetupActionDialog> createState() => _SetupActionDialogState();
}

class _SetupActionDialogState extends State<_SetupActionDialog> {
  final _text = <String, TextEditingController>{};
  List<SetupField>? _fields;
  SetupReview? _review;
  String? _message;
  bool _busy = true, _applying = false;

  @override
  void initState() {
    super.initState();
    if (widget.action.editable) {
      _read();
    } else {
      _preview();
    }
  }

  @override
  void dispose() {
    widget.store.closeSetup();
    _clearText();
    super.dispose();
  }

  void _clearText() {
    for (final controller in _text.values) {
      controller.dispose();
    }
    _text.clear();
  }

  Future<void> _run(Future<void> Function() step) async {
    setState(() {
      _busy = true;
      _message = null;
    });
    try {
      await step();
    } on SetupException catch (error) {
      _message = error.message;
    } catch (_) {
      _message = _applying
          ? 'Result unknown. Check the mixer before trying again.'
          : 'Could not read the mixer. Try again.';
    }
    if (mounted) setState(() => _busy = _applying = false);
  }

  Future<void> _read() => _run(() async {
    _review = null;
    final fields = await widget.store.readSetup(widget.action.id);
    if (!mounted) return;
    _clearText();
    for (final field in fields) {
      _text[field.id] = TextEditingController(text: field.value);
    }
    _fields = fields;
  });

  Future<void> _preview() => _run(() async {
    final values = {...widget.values};
    for (final field in _fields ?? const <SetupField>[]) {
      final text = _text[field.id]!.text;
      switch (field.kind) {
        case SetupFieldKind.text || SetupFieldKind.choice:
          values[field.id] = text;
        case SetupFieldKind.dateTime:
          values[field.id] = _now();
        case SetupFieldKind.secret:
          // Only say that a new one follows, and how long it is.
          if (text.isNotEmpty) values[field.id] = '${text.length}';
        case SetupFieldKind.readOnly:
          break;
      }
    }
    _review = await widget.store.reviewSetup(widget.action.id, values);
  });

  Future<void> _apply(SetupReview review) {
    final secret = _fields
        ?.where((f) => f.kind == SetupFieldKind.secret)
        .map((f) => _text[f.id]!.text)
        .where((text) => text.isNotEmpty)
        .firstOrNull;
    _applying = true;
    return _run(() async {
      try {
        final message = await widget.store.applySetup(review, secret: secret);
        _message = message;
      } finally {
        _review = null;
        _fields = null;
        _clearText();
      }
    });
  }

  static String _now() => DateTime.now().toIso8601String().split('.').first;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final review = _review;
      final stale =
          review != null && !_applying &&
          !widget.store.setupReviewIsCurrent(review);
      final blocked = widget.store.setupUnavailable;
      final editing = !_busy && review == null && _fields != null;
      return PopScope<void>(
        canPop: !_applying,
        child: ConsoleDialog(
          title: widget.action.label,
          content: SizedBox(
            width: AppDesign.dialogMaxWidth,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: AppDesign.spaceMd,
              children: [
                ConsoleBusyBar(busy: _busy),
                // Two lines hold every message, before there is one.
                SizedBox(
                  height: ConsoleStatusLine.heightOf(
                    context,
                    ConsoleTextRole.body,
                  ) * 2,
                  child: _busy
                      ? null
                      : switch (_message ?? blocked) {
                          final String text => _line(
                            context,
                            text,
                            warn: _fields != null,
                          ),
                          _ => null,
                        },
                ),
                ...[
                  if (stale)
                    _line(context, 'Mixer changed. Review again.', warn: true)
                  else if (review != null)
                    ..._changes(context, review)
                  else if (_fields case final fields?)
                    for (final field in fields)
                      AbsorbPointer(
                        absorbing: _busy,
                        child: Opacity(
                          opacity: _busy ? .5 : 1,
                          child: _field(field),
                        ),
                      ),
                ],
              ],
            ),
          ),
          actions: [
            ConsoleButton(
              label: review == null && _message != null && !editing
                  ? 'Close'
                  : 'Cancel',
              variant: ConsoleButtonVariant.quiet,
              size: ConsoleButtonSize.regular,
              onPressed: _applying ? null : () => Navigator.pop(context),
            ),
            if (review == null && _message == null && !_applying ||
                editing ||
                stale)
              ConsoleButton(
                label: 'Review',
                variant: ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.regular,
                onPressed: _busy || blocked != null || !editing && !stale
                    ? null
                    : () {
                        FocusScope.of(context).unfocus();
                        _preview();
                      },
              )
            else if (review != null)
              ConsoleButton(
                label: review.confirm,
                variant: review.destructive
                    ? ConsoleButtonVariant.destructive
                    : ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.regular,
                onPressed: _busy ? null : () => _apply(review),
              ),
          ],
        ),
      );
    },
  );

  Widget _line(BuildContext context, String text, {bool warn = false}) {
    final p = ConsolePalette.of(context);
    return Text(
      text,
      style: AppDesign.type(AppDesign.body, color: warn ? p.amber : p.text),
    );
  }

  Widget _field(SetupField field) {
    final controller = _text[field.id]!;
    if (field.kind == SetupFieldKind.choice) {
      return Row(
        children: [
          Expanded(child: Text(field.label)),
          ConsoleSelect<String>(
            label: field.label,
            value: controller.text,
            options: [for (final choice in field.choices) (choice, choice)],
            onChanged: (value) => setState(() => controller.text = value),
          ),
        ],
      );
    }
    if (field.kind == SetupFieldKind.readOnly ||
        field.kind == SetupFieldKind.dateTime) {
      return Row(
        children: [
          Expanded(child: Text(field.label)),
          Text(
            field.kind == SetupFieldKind.readOnly
                ? field.value
                : _now().replaceFirst('T', ' '),
          ),
        ],
      );
    }
    return TextField(
      controller: controller,
      obscureText: field.kind == SetupFieldKind.secret,
      autocorrect: false,
      enableSuggestions: false,
      enableIMEPersonalizedLearning: false,
      decoration: InputDecoration(
        isDense: true,
        labelText: field.label,
        helperText: field.hint,
        helperMaxLines: 3,
      ),
    );
  }

  List<Widget> _changes(BuildContext context, SetupReview review) {
    final targets = {
      for (final change in review.changes)
        if (change.target.isEmpty ||
            widget.store.setupTargetLabel(change.target) != null)
          change.target,
    };
    return [
      for (final text in review.warnings) _line(context, text, warn: true),
      for (final text in review.notes) _line(context, text),
      if (review.lost.isNotEmpty) _list(context, 'Reset', review.lost),
      if (review.kept.isNotEmpty) _list(context, 'Kept', review.kept),
      if (targets.isEmpty && review.lost.isEmpty)
        _line(context, 'No other setting changes.'),
      for (final target in targets)
        _group(
          context,
          target.isEmpty ? null : widget.store.setupTargetLabel(target),
          review.changes.where((c) => c.target == target),
        ),
    ];
  }

  Widget _panel(BuildContext context, String? title, List<Widget> rows) {
    final p = ConsolePalette.of(context);
    return Container(
      padding: AppDesign.controlPadding,
      decoration: BoxDecoration(color: p.well, borderRadius: AppDesign.radius),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceXs,
        children: [
          if (title != null)
            Text(
              title,
              style: AppDesign.type(
                AppDesign.controlLabel,
                color: p.text,
                weight: FontWeight.w600,
              ),
            ),
          ...rows,
        ],
      ),
    );
  }

  Widget _list(BuildContext context, String title, List<String> items) {
    final p = ConsolePalette.of(context);
    return _panel(context, title, [
      for (final item in items)
        Text(item, style: AppDesign.type(AppDesign.body, color: p.mutedText)),
    ]);
  }

  Widget _group(
    BuildContext context,
    String? title,
    Iterable<SetupChange> changes,
  ) {
    final p = ConsolePalette.of(context);
    final from = AppDesign.type(AppDesign.body, color: p.mutedText);
    return _panel(context, title, [
      for (final row in changes)
        Wrap(
          spacing: AppDesign.spaceSm,
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(row.label, style: from),
            Text.rich(
              TextSpan(
                style: from,
                children: [
                  TextSpan(text: '${row.before} → '),
                  TextSpan(
                    text: row.after,
                    style: AppDesign.type(
                      AppDesign.body,
                      color: p.accent,
                      weight: FontWeight.w600,
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
    ]);
  }
}
