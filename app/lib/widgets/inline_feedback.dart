import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

/// Operation feedback shown without changing the owning surface's layout.
class InlineFeedbackController extends ValueNotifier<String?> {
  InlineFeedbackController() : super(null);
  int _revision = 0;
  void show(String message) {
    _revision++;
    if (value == message) {
      notifyListeners();
    } else {
      value = message;
    }
  }

  void clear() => value = null;
}

class InlineFeedbackView extends StatefulWidget {
  const InlineFeedbackView({
    super.key,
    required this.controller,
    this.child = const SizedBox.shrink(),
  });
  final InlineFeedbackController controller;
  final Widget child;
  @override
  State<InlineFeedbackView> createState() => _InlineFeedbackViewState();
}

class _InlineFeedbackViewState extends State<InlineFeedbackView> {
  VoidCallback? _dismiss;
  int _revision = 0;
  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_changed);
    _changed();
  }

  @override
  void didUpdateWidget(InlineFeedbackView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_changed);
      widget.controller.addListener(_changed);
      _changed();
    }
  }

  void _changed() {
    final revision = ++_revision;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || revision != _revision) return;
      _dismiss?.call();
      final message = widget.controller.value;
      _dismiss = message == null ? null : showConsoleFeedback(context, message);
    });
    WidgetsBinding.instance.ensureVisualUpdate();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_changed);
    _dismiss?.call();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

class InlineFeedbackScope extends StatefulWidget {
  const InlineFeedbackScope({
    super.key,
    required this.builder,
    this.expand = false,
    this.controller,
  });
  final WidgetBuilder builder;
  final bool expand;
  final InlineFeedbackController? controller;
  static void show(BuildContext context, String message) {
    final state = context.findAncestorStateOfType<_InlineFeedbackScopeState>();
    assert(state != null, 'Inline feedback requires a local scope');
    state?._controller.show(message);
  }

  /// Retire only the feedback visible when an edit began. A later error
  /// from a different control must survive an in-flight confirmation.
  static VoidCallback clearOnSuccess(BuildContext context) {
    final scope = context.findAncestorStateOfType<_InlineFeedbackScopeState>();
    final controller = scope?._controller;
    final revision = controller?._revision;
    return () {
      if (scope != null &&
          scope.mounted &&
          identical(scope._controller, controller) &&
          scope._controller._revision == revision) {
        scope._controller.clear();
      }
    };
  }

  @override
  State<InlineFeedbackScope> createState() => _InlineFeedbackScopeState();
}

class _InlineFeedbackScopeState extends State<InlineFeedbackScope> {
  late final _owned = InlineFeedbackController();
  InlineFeedbackController get _controller => widget.controller ?? _owned;
  @override
  void dispose() {
    _owned.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => InlineFeedbackView(
    controller: _controller,
    child: widget.expand
        ? SizedBox.expand(child: Builder(builder: widget.builder))
        : Builder(builder: widget.builder),
  );
}
