#!/usr/bin/env rust-script
//! Test script to verify Steam Workshop API is working
//! Run with: cargo script test-workshop.rs

use std::collections::HashMap;
use std::env;

#[tokio::main]
async fn main() {
    // Load API key from environment
    let api_key = env::var("STEAM_API_KEY").expect("STEAM_API_KEY not set");
    println!("✓ API Key loaded: {}...", &api_key[..8]);

    // Test 1: Get popular wallpapers using QueryFiles
    println!("\n=== Test 1: QueryFiles (Search) ===");
    test_query_files(&api_key).await;

    // Test 2: Get specific wallpaper details
    println!("\n=== Test 2: GetPublishedFileDetails ===");
    test_get_details().await;
}

async fn test_query_files(api_key: &str) {
    let client = reqwest::Client::new();
    let url = "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/";

    let mut params = HashMap::new();
    params.insert("key", api_key);
    params.insert("appid", "431960");
    params.insert("numperpage", "5");
    params.insert("query_type", "9"); // Ranked by trend
    params.insert("return_vote_data", "1");
    params.insert("return_tags", "1");
    params.insert("return_previews", "1");

    println!("Requesting: {}", url);
    println!("Parameters: {:?}", params);

    match client.get(url).query(&params).send().await {
        Ok(response) => {
            println!("✓ Response status: {}", response.status());

            match response.json::<serde_json::Value>().await {
                Ok(json) => {
                    println!("✓ JSON parsed successfully");

                    // Pretty print the response
                    println!("\n--- Response JSON ---");
                    println!("{}", serde_json::to_string_pretty(&json).unwrap());

                    // Check if we got wallpapers
                    if let Some(details) = json["response"]["publishedfiledetails"].as_array() {
                        println!("\n✓ Found {} wallpapers", details.len());

                        for (i, item) in details.iter().enumerate() {
                            if let Some(title) = item["title"].as_str() {
                                let id = item["publishedfileid"].as_str().unwrap_or("unknown");
                                println!("  {}. {} (ID: {})", i + 1, title, id);
                            }
                        }
                    } else {
                        println!("❌ No wallpapers found in response");
                    }
                }
                Err(e) => println!("❌ Failed to parse JSON: {}", e),
            }
        }
        Err(e) => println!("❌ Request failed: {}", e),
    }
}

async fn test_get_details() {
    let client = reqwest::Client::new();
    let url = "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";

    let params = [
        ("itemcount", "1"),
        ("publishedfileids[0]", "3509243656"),
    ];

    println!("Requesting: {}", url);

    match client.post(url).form(&params).send().await {
        Ok(response) => {
            println!("✓ Response status: {}", response.status());

            match response.json::<serde_json::Value>().await {
                Ok(json) => {
                    println!("✓ JSON parsed successfully");

                    if let Some(details) = json["response"]["publishedfiledetails"].as_array() {
                        if let Some(item) = details.first() {
                            if let Some(title) = item["title"].as_str() {
                                println!("✓ Wallpaper: {}", title);
                            }
                        }
                    }
                }
                Err(e) => println!("❌ Failed to parse JSON: {}", e),
            }
        }
        Err(e) => println!("❌ Request failed: {}", e),
    }
}
