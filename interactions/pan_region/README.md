# aimer_pan_region

A region that lets its child be zoomed and moved: `PanRegion<W>`.

A pinch of the trackpad or of two fingers zooms the child about the point it happens at, a drag or a scroll moves it, and a
double click or the trackpad's smart zoom takes it back to fitted. The child is laid out as large as the region; the region cuts
what the zoom pushes out of it, and never lets the child leave an empty edge.

The zoom and the offset live in a `PanController`, which the owner of the region keeps so that it can zoom with a button, say what
the zoom is, or put the child back.
