//! A picture a tool saved in the session's folder (an MCP server's `image`
//! block, `capability-mcp`) is read back by `describe_image` in a real run.
//! The weak model first passes the bare file name, as it often drops a
//! folder; that is not found, and the retry with the path the result named
//! reaches the vision call through the run's own model.

use super::*;
use base64::Engine as _;
use capabilities_core::SessionLayout;
use std::path::Path;

/// A real 1x1 PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

#[tokio::test]
async fn describe_image_reads_a_picture_saved_in_the_session_folder() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    // Where the memory capability puts the session's pictures.
    let layout =
        SessionLayout::under(Path::new(".lulu/sessions"), "bad-model").expect("a safe session id");
    let images = dir.path().join(&layout.images);
    std::fs::create_dir_all(&images).expect("the images folder");
    let picture = images.join("take_screenshot-1.png");
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .expect("the fixture is base64");
    std::fs::write(&picture, &png).expect("write the picture");
    let path = picture.display().to_string();

    let model = ScriptedModel::new(vec![
        call_turn("v1", "describe_image", &read_args("take_screenshot-1.png")),
        call_turn("v2", "describe_image", &read_args(&path)),
        text_turn("The page shows one transparent pixel."),
    ])
    .with_completion("a single transparent pixel");
    let completions = model.completions.clone();
    let vision = capability_vision::register();
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys");
    for tool in io.tools().into_iter().chain(vision.tools()) {
        builder = builder.tool(tool);
    }
    let runner = Arc::new(
        builder
            .capabilities(vec![
                Arc::new(io) as Arc<dyn Capability>,
                capability_sanitizer::register(),
                vision,
                capability_grounding::register(),
                Arc::new(PermissionCapability::default()),
            ])
            .build()
            .expect("test agent has a model"),
    );

    let result = runner
        .run_request(ctx, RunRequest::prompt("what does the screenshot show?"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(
        results[0].contains("file not found"),
        "the bare name is not found: {}",
        results[0]
    );
    assert!(
        results[1].contains("a single transparent pixel"),
        "the description comes back: {}",
        results[1]
    );
    let completions = completions.lock().expect("completions");
    assert_eq!(completions.len(), 1, "one vision call, for the real path");
    let shown = completions[0].messages[0].parts.iter().any(|part| {
        matches!(part, Part::Image { media_type, data } if media_type == "image/png" && **data == *PNG)
    });
    assert!(shown, "the vision call carries the saved PNG");
    assert_eq!(
        result.end,
        RunEnd::Output("The page shows one transparent pixel.".into())
    );
}
