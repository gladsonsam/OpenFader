// Shell frame: header plus routed content.
library;

import 'package:material_ui/material_ui.dart';
import '../palette.dart';

class U4Shell extends StatelessWidget {
  final Widget header;
  final Widget child;
  final bool bottomSafeArea;

  const U4Shell({
    super.key,
    required this.header,
    required this.child,
    this.bottomSafeArea = true,
  });

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      // Modal editors carry their own keyboard insets, so the console keeps its size.
      resizeToAvoidBottomInset: false,
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
        bottom: bottomSafeArea,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            header,
            Expanded(child: child),
          ],
        ),
      ),
    );
  }
}
